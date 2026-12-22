//! Port of `odoo/addons/account/models/account_move_send.py`, the DEFAULTS
//! section (lines 23-115) (unit account-mdl-account_move_line_tax_details):
//! the default sending settings of the send wizards.
//!
//! The recordset arguments of the `@api.model` methods (`move`,
//! `mail_template`, ...) travel through the dynamic calls as record ids; the
//! `move_data` dicts travel as plain `Value` objects.

use odoo::prelude::*;

use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::shared::{browse_arg, call_ids, call_optional_value, call_value, ids_of_value, rec_ids_value, value_list_contains};

/// `value or default` — Python's `or` on the falsy values (`None`, `False`,
/// `''`, `[]`, empty recordsets).
pub(crate) fn or_value(value: Value, default: Value) -> Value {
    if value.is_truthy() {
        value
    } else {
        default
    }
}

// ---------------------------------------------------------------------------
// DEFAULTS (account_move_send.py:23-86).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_default_sending_methods(self, move)` (`@api.model`,
    /// account_move_send.py:28): by default, we use the sending method set on
    /// the partner or email.
    pub async fn _get_default_sending_methods(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        p.done()?;
        let move_ = browse_arg(recs, "account.move", &move_value);
        move_.ensure_one()?;
        // move.commercial_partner_id.with_company(move.company_id).invoice_sending_method or 'email'
        let commercial_partner = move_.recs("commercial_partner_id").await?;
        let with_company = commercial_partner.with_company(&move_.recs("company_id").await?).await?;
        let sending_method = with_company.get("invoice_sending_method").await?;
        Ok(Ret::Value(Value::from_vec(vec![or_value(sending_method, v!("email"))])))
    }
}

odoo_orm::method! {
    /// `_get_all_extra_edis(self)` (`@api.model`, account_move_send.py:33):
    /// returns a dict representing EDI data such as:
    /// `{ 'edi_key': {'label': 'EDI label', 'is_applicable': function,
    /// 'help': 'optional help'} }`. TO OVERRIDE (the EDI addons).
    pub async fn _get_all_extra_edis(
        _recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}

odoo_orm::method! {
    /// `_get_default_extra_edis(self, move)` (`@api.model`,
    /// account_move_send.py:40): by default, we use all applicable extra EDIs.
    pub async fn _get_default_extra_edis(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        p.done()?;
        let move_ = browse_arg(recs, "account.move", &move_value);
        move_.ensure_one()?;
        let move_ids = rec_ids_value(&move_)?;
        let extra_edis = call_value(recs.call("_get_all_extra_edis", &[], &Object::new()).await?);
        let mut applicable = Vec::new();
        if let Some(entries) = extra_edis.as_object() {
            for (edi_key, edi_vals) in entries {
                // Python: `edi_vals['is_applicable'](move)` — the extra-EDI
                // dicts carry callables, which cannot travel through a
                // dynamic call; an override of `_get_all_extra_edis` exposes
                // `is_applicable` as the *name* of an `account.move.send`
                // method taking `(move)` (see the status file).
                let is_applicable = edi_vals
                    .get("is_applicable")
                    .ok_or_else(|| OdooError::internal(format!("KeyError: 'is_applicable' in the extra EDI '{edi_key}'")))?;
                let is_applicable_name = is_applicable.as_str().ok_or_else(|| {
                    OdooError::internal(format!(
                        "the extra EDI '{edi_key}' is_applicable must travel as a method name through the dynamic call"
                    ))
                })?;
                let result = call_value(
                    recs.call(is_applicable_name, &[move_ids.clone()], &Object::new()).await?,
                );
                if result.is_truthy() {
                    applicable.push(Value::from(edi_key.as_str()));
                }
            }
        }
        Ok(Ret::Value(Value::from_vec(applicable)))
    }
}

odoo_orm::method! {
    /// `_get_default_invoice_edi_format(self, move, **kwargs)` (`@api.model`,
    /// account_move_send.py:46): by default, we generate the EDI format set
    /// on partner.
    pub async fn _get_default_invoice_edi_format(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        let _extra_kwargs = p.remaining(); // **kwargs, accepted and ignored
        let move_ = browse_arg(recs, "account.move", &move_value);
        move_.ensure_one()?;
        // move.commercial_partner_id.with_company(move.company_id).invoice_edi_format
        let commercial_partner = move_.recs("commercial_partner_id").await?;
        let with_company = commercial_partner.with_company(&move_.recs("company_id").await?).await?;
        Ok(Ret::Value(with_company.get("invoice_edi_format").await?))
    }
}

odoo_orm::method! {
    /// `_get_default_pdf_report_id(self, move)` (`@api.model`,
    /// account_move_send.py:51): the report of the partner, of the journal,
    /// else `account.account_invoices` when it applies to the move.
    pub async fn _get_default_pdf_report_id(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        p.done()?;
        let move_ = browse_arg(recs, "account.move", &move_value);
        move_.ensure_one()?;
        let report = get_default_pdf_report_id_impl(recs, &move_).await?;
        Ok(Ret::Records(report))
    }
}

/// The body of `_get_default_pdf_report_id` (account_move_send.py:51), on the
/// typed shapes: the `ir.actions.report` recordset.
pub(crate) async fn get_default_pdf_report_id_impl(recs: &Records, move_: &Records) -> OdooResult<Records> {
    let report_model = recs.model("ir.actions.report");
    let company = move_.recs("company_id").await?;
    // if partner_default_template := move.commercial_partner_id.with_company(
    //         move.company_id).invoice_template_pdf_report_id:
    let commercial_partner = move_.recs("commercial_partner_id").await?;
    let partner_default_template = commercial_partner
        .with_company(&company)
        .await?
        .get("invoice_template_pdf_report_id")
        .await?;
    if partner_default_template.is_truthy() {
        return Ok(report_model.browse(ids_of_value(&partner_default_template)));
    }
    // if journal_default_template := move.journal_id.with_company(
    //         move.company_id).invoice_template_pdf_report_id:
    let journal_default_template = move_
        .recs("journal_id")
        .await?
        .with_company(&company)
        .await?
        .get("invoice_template_pdf_report_id")
        .await?;
    if journal_default_template.is_truthy() {
        return Ok(report_model.browse(ids_of_value(&journal_default_template)));
    }
    // action_report = self.env.ref('account.account_invoices')
    let action_report = recs
        .env()
        .ref_("account.account_invoices", true)
        .await?
        .ok_or_else(|| OdooError::internal("No record found for unique ID account.account_invoices."))?;
    // if move._is_action_report_available(action_report):
    let is_available = call_value(
        move_.call("_is_action_report_available", &[rec_ids_value(&action_report)?], &Object::new()).await?,
    );
    if is_available.is_truthy() {
        return Ok(action_report);
    }
    Err(OdooError::user("There is no template that applies to this move type."))
}

odoo_orm::method! {
    /// `_get_default_mail_template_id(self, move)` (`@api.model`,
    /// account_move_send.py:66).
    pub async fn _get_default_mail_template_id(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        p.done()?;
        let move_ = browse_arg(recs, "account.move", &move_value);
        move_.ensure_one()?;
        // move._get_mail_template()
        let template = super::shared::call_recs(
            move_.call("_get_mail_template", &[], &Object::new()).await?,
            &recs.model("mail.template"),
        );
        Ok(Ret::Records(template))
    }
}

// ---------------------------------------------------------------------------
// `_get_default_sending_settings` (account_move_send.py:69).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_default_sending_settings(self, move, from_cron=False, **custom_settings)`
    /// (`@api.model`, account_move_send.py:70): returns a dict with all the
    /// necessary data to generate and send invoices. Either takes the provided
    /// custom_settings, or the default value.
    pub async fn _get_default_sending_settings(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        let from_cron: bool = p.get("from_cron", false)?;
        let (remaining_args, custom_settings) = p.remaining(); // **custom_settings
        if !remaining_args.is_empty() {
            return Err(OdooError::internal(format!(
                "_get_default_sending_settings() got {} unexpected positional argument(s)",
                remaining_args.len()
            )));
        }
        let move_ = browse_arg(recs, "account.move", &move_value);
        move_.ensure_one()?;
        let move_ids = rec_ids_value(&move_)?;
        let vals = get_default_sending_settings_impl(recs, &move_, &move_ids, from_cron, &custom_settings).await?;
        Ok(Ret::Value(Value::Object(vals)))
    }
}

/// The body of `_get_default_sending_settings` (account_move_send.py:70): the
/// settings dict, in the insertion order of the Python dict.
pub(crate) async fn get_default_sending_settings_impl(
    recs: &Records,
    move_: &Records,
    move_ids: &Value,
    from_cron: bool,
    custom_settings: &Object,
) -> OdooResult<Object> {
    // move.sending_data, read once for the `from_cron` lookups of get_setting
    let sending_data: Value = if from_cron { move_.get("sending_data").await? } else { Value::Null };
    // def get_setting(key, from_cron=False, default_value=None):
    //     return custom_settings.get(key) if key in custom_settings \
    //         else move.sending_data.get(key) if from_cron else default_value
    let get_setting = |key: &str, from_cron: bool, default_value: Value| -> OdooResult<Value> {
        if let Some(value) = custom_settings.get(key) {
            return Ok(value.clone());
        }
        if from_cron {
            // a non-dict sending_data is Python's `False.get(key)`: AttributeError
            if sending_data.as_object().is_none() {
                return Err(OdooError::internal(
                    "'bool' object has no attribute 'get' (move.sending_data is not a dict)",
                ));
            }
            return Ok(sending_data.get(key).cloned().unwrap_or(Value::Null));
        }
        Ok(default_value)
    };

    let mut vals = Object::new();
    // 'sending_methods': get_setting('sending_methods',
    //         default_value=self._get_default_sending_methods(move)) or []
    let sending_methods = or_value(
        get_setting(
            "sending_methods",
            false,
            call_value(recs.call("_get_default_sending_methods", &[move_ids.clone()], &Object::new()).await?),
        )?,
        Value::Array(Vec::new()),
    );
    vals.insert("sending_methods".to_string(), sending_methods.clone());
    // 'extra_edis': get_setting('extra_edis',
    //         default_value=self._get_default_extra_edis(move)) or []
    let extra_edis = or_value(
        get_setting(
            "extra_edis",
            false,
            call_value(recs.call("_get_default_extra_edis", &[move_ids.clone()], &Object::new()).await?),
        )?,
        Value::Array(Vec::new()),
    );
    vals.insert("extra_edis".to_string(), extra_edis.clone());
    // 'pdf_report': get_setting('pdf_report') or self._get_default_pdf_report_id(move)
    let pdf_report = or_value(
        get_setting("pdf_report", false, Value::Null)?,
        call_ids(recs.call("_get_default_pdf_report_id", &[move_ids.clone()], &Object::new()).await?),
    );
    vals.insert("pdf_report".to_string(), pdf_report.clone());
    // 'author_user_id': get_setting('author_user_id', from_cron=from_cron) or self.env.user.id
    let author_user_id = or_value(get_setting("author_user_id", from_cron, Value::Null)?, {
        let user_id = recs.env().user().ids().first().map(Id::to_value).unwrap_or(Value::Bool(false));
        user_id
    });
    vals.insert("author_user_id".to_string(), author_user_id);
    // 'author_partner_id': get_setting('author_partner_id', from_cron=from_cron) \
    //         or self.env.user.partner_id.id
    let author_partner_id = or_value(
        get_setting("author_partner_id", from_cron, Value::Null)?,
        recs.env().user().recs("partner_id").await?.ids().first().map(Id::to_value).unwrap_or(Value::Bool(false)),
    );
    vals.insert("author_partner_id".to_string(), author_partner_id);
    // vals['invoice_edi_format'] = get_setting('invoice_edi_format', default_value=
    //         self._get_default_invoice_edi_format(move, sending_methods=vals['sending_methods']))
    let mut edi_format_kwargs = Object::new();
    edi_format_kwargs.insert("sending_methods".to_string(), sending_methods.clone());
    let invoice_edi_format = get_setting(
        "invoice_edi_format",
        false,
        call_optional_value(
            recs.call("_get_default_invoice_edi_format", &[move_ids.clone()], &edi_format_kwargs).await?,
        ),
    )?;
    vals.insert("invoice_edi_format".to_string(), invoice_edi_format.clone());
    // mail_template = get_setting('mail_template') or self._get_default_mail_template_id(move)
    let mail_template = or_value(
        get_setting("mail_template", false, Value::Null)?,
        call_ids(recs.call("_get_default_mail_template_id", &[move_ids.clone()], &Object::new()).await?),
    );
    if value_list_contains(&sending_methods, &v!("email")) {
        // mail_lang = get_setting('mail_lang') or self._get_default_mail_lang(move, mail_template)
        let mail_lang = or_value(
            get_setting("mail_lang", false, Value::Null)?,
            call_optional_value(
                recs.call("_get_default_mail_lang", &[move_ids.clone(), mail_template.clone()], &Object::new()).await?,
            ),
        );
        vals.insert("mail_template".to_string(), mail_template.clone());
        vals.insert("mail_lang".to_string(), mail_lang.clone());
        // 'mail_body': get_setting('mail_body', default_value=
        //         self._get_default_mail_body(move, mail_template, mail_lang))
        vals.insert(
            "mail_body".to_string(),
            get_setting(
                "mail_body",
                false,
                call_optional_value(
                    recs.call("_get_default_mail_body", &[move_ids.clone(), mail_template.clone(), mail_lang.clone()], &Object::new())
                        .await?,
                ),
            )?,
        );
        // 'mail_subject': get_setting('mail_subject', default_value=
        //         self._get_default_mail_subject(move, mail_template, mail_lang))
        vals.insert(
            "mail_subject".to_string(),
            get_setting(
                "mail_subject",
                false,
                call_optional_value(
                    recs
                        .call("_get_default_mail_subject", &[move_ids.clone(), mail_template.clone(), mail_lang.clone()], &Object::new())
                        .await?,
                ),
            )?,
        );
        // 'mail_partner_ids': get_setting('mail_partner_ids', default_value=
        //         self._get_default_mail_partner_ids(move, mail_template, mail_lang).ids)
        let mail_partner_ids_default = super::shared::call_recs(
            recs
                .call("_get_default_mail_partner_ids", &[move_ids.clone(), mail_template.clone(), mail_lang.clone()], &Object::new())
                .await?,
            &recs.model("res.partner"),
        );
        vals.insert(
            "mail_partner_ids".to_string(),
            get_setting("mail_partner_ids", false, super::shared::ids_value_list(&mail_partner_ids_default))?,
        );
        // 'reply_to': get_setting('reply_to') or self._get_mail_default_field_value_from_template(
        //         mail_template, mail_lang, move, 'reply_to')
        let mut reply_to_kwargs = Object::new();
        reply_to_kwargs.insert("field".to_string(), v!("reply_to"));
        vals.insert(
            "reply_to".to_string(),
            or_value(
                get_setting("reply_to", false, Value::Null)?,
                call_optional_value(
                    recs
                        .call(
                            "_get_mail_default_field_value_from_template",
                            &[mail_template.clone(), mail_lang.clone(), move_ids.clone()],
                            &reply_to_kwargs,
                        )
                        .await?,
                ),
            ),
        );
    }
    // Add mail attachments if sending methods support them
    // if self._display_attachments_widget(vals['invoice_edi_format'],
    //         vals['sending_methods'] + vals['extra_edis']):
    let mut methods_plus_edis = match sending_methods.as_slice() {
        Some(items) => items.to_vec(),
        None => Vec::new(),
    };
    methods_plus_edis.extend(extra_edis.as_slice().unwrap_or_default().iter().cloned());
    let display_widget = call_value(
        recs
            .call("_display_attachments_widget", &[invoice_edi_format.clone(), Value::from_vec(methods_plus_edis)], &Object::new())
            .await?,
    );
    if display_widget.is_truthy() {
        // mail_attachments_widget = self.with_context(sending_method=vals['sending_methods'])
        //         ._get_default_mail_attachments_widget(move, mail_template,
        //                 invoice_edi_format=..., extra_edis=..., pdf_report=...)
        let mut widget_kwargs = Object::new();
        widget_kwargs.insert("invoice_edi_format".to_string(), invoice_edi_format.clone());
        widget_kwargs.insert("extra_edis".to_string(), extra_edis.clone());
        widget_kwargs.insert("pdf_report".to_string(), pdf_report.clone());
        let mail_attachments_widget = call_optional_value(
            recs
                .with_context(vals! {"sending_method": sending_methods.clone()})
                .call("_get_default_mail_attachments_widget", &[move_ids.clone(), mail_template.clone()], &widget_kwargs)
                .await?,
        );
        vals.insert(
            "mail_attachments_widget".to_string(),
            get_setting("mail_attachments_widget", false, mail_attachments_widget)?,
        );
    }
    Ok(vals)
}

// ---------------------------------------------------------------------------
// `_get_applicable_sending_methods` (account_move_send.py:108).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_applicable_sending_methods(self, move, move_data=None)`
    /// (`@api.model`, account_move_send.py:109): the sending methods of the
    /// settings that apply to the move.
    pub async fn _get_applicable_sending_methods(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        let move_data: Value = p.get("move_data", Value::Bool(false))?;
        p.done()?;
        let move_ = browse_arg(recs, "account.move", &move_value);
        move_.ensure_one()?;
        let move_ids = rec_ids_value(&move_)?;
        // sending_settings = move_data or self._get_default_sending_settings(move)
        let sending_settings = if move_data.is_truthy() {
            Object::from_value(&move_data)?
        } else {
            let settings = call_value(
                recs.call("_get_default_sending_settings", &[move_ids.clone()], &Object::new()).await?,
            );
            Object::from_value(&settings)?
        };
        let sending_methods = sending_settings
            .get("sending_methods")
            .ok_or_else(|| OdooError::internal("KeyError: 'sending_methods' in the sending settings"))?
            .clone();
        // Python: `self._is_applicable_to_move(sending_method, move, **sending_settings)`
        // — the whole settings dict is spread as the keyword arguments.
        let applicability_kwargs = sending_settings.clone();
        let mut applicable = Vec::new();
        for sending_method in sending_methods.as_slice().unwrap_or_default() {
            let result = call_value(
                recs
                    .call("_is_applicable_to_move", &[sending_method.clone(), move_ids.clone()], &applicability_kwargs)
                    .await?,
            );
            if result.is_truthy() {
                applicable.push(sending_method.clone());
            }
        }
        Ok(Ret::Value(Value::from_vec(applicable)))
    }
}
