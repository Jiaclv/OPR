//! Port of `odoo/addons/mail/wizard/mail_template_preview.py` (unit
//! mail-wiz-mail_followers_edit): `MailTemplatePreview`
//! (`mail.template.preview`), the wizard previewing a mail template on a
//! record of its target model, for one installed language.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::fields::{DefaultFn, FieldArgs, FieldDef, SanitizeSpec, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_tools::date_utils::RelativeDelta;

use super::{db_id, model_of, ret_object, ret_value};

/// `_MAIL_TEMPLATE_FIELDS` (mail_template_preview.py:11): the mail.template
/// fields the preview renders.
pub(crate) const MAIL_TEMPLATE_FIELDS: [&str; 11] = [
    "attachment_ids",
    "body_html",
    "subject",
    "email_cc",
    "email_from",
    "email_to",
    "partner_to",
    "partner_cc",
    "report_template_ids",
    "reply_to",
    "scheduled_date",
];

/// The default of the `lang` field: `default=lambda self: self.env.user.lang`
/// (mail_template_preview.py:42).
fn user_lang_default() -> DefaultFn {
    Arc::new(|recs: &Records| {
        Box::pin(async move { recs.env().user().get("lang").await })
            as odoo_orm::fields::BoxedFieldFuture<'_, Value>
    })
}

/// `class MailTemplatePreview(models.TransientModel)`
/// (mail_template_preview.py:8). `_name = 'mail.template.preview'`.
pub struct MailTemplatePreview;

impl ModelDef for MailTemplatePreview {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.template.preview")           // _name
            .description("Email Template Preview")         // _description
            .transient()                                   // models.TransientModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("mail_template_id", "mail.template")
                .string("Related Mail Template")
                .required(true),
            FieldDef::many2one("model_id", "ir.model")
                .string("Targeted model")
                .related("mail_template_id.model_id"),
            FieldDef::reference("resource_ref", SelectionSpec::Method("_selection_target_model"))
                .string("Record")
                .compute("_compute_resource_ref")
                .compute_sudo(false)
                .readonly(false)
                .store(true),
            FieldDef::selection("lang", SelectionSpec::Method("_selection_languages"))
                .string("Template Preview Language")
                .default(user_lang_default()),
            FieldDef::boolean("no_record").string("No Record").compute("_compute_no_record"),
            FieldDef::char("error_msg").string("Error Message").compute("_compute_mail_template_fields"),
            // Fields same than the mail.template model, computed with resource_ref and lang
            FieldDef::char("subject").string("Subject").compute("_compute_mail_template_fields"),
            FieldDef::char("email_from")
                .string("From")
                .compute("_compute_mail_template_fields")
                .help("Sender address"),
            FieldDef::char("email_to")
                .string("To")
                .compute("_compute_mail_template_fields")
                .help("Comma-separated recipient addresses"),
            FieldDef::char("email_cc")
                .string("Cc")
                .compute("_compute_mail_template_fields")
                .help("Carbon copy recipients"),
            FieldDef::char("reply_to")
                .string("Reply-To")
                .compute("_compute_mail_template_fields")
                .help("Preferred response address"),
            FieldDef::char("scheduled_date")
                .string("Scheduled Date")
                .compute("_compute_mail_template_fields")
                .help("The queue manager will send the email after the date"),
            FieldDef::html("body_html")
                .string("Body")
                .compute("_compute_mail_template_fields")
                .sanitize(SanitizeSpec::Bool(false)),
            FieldDef::many2many("attachment_ids", "ir.attachment", "", "", "")
                .string("Attachments")
                .compute("_compute_mail_template_fields"),
            FieldDef::boolean("has_attachments").compute("_compute_has_attachments"),
            FieldDef::boolean("has_several_languages_installed")
                .compute("_compute_has_several_languages_installed"),
            FieldDef::char("recipient_names")
                .string("Recipient Names")
                .compute("_compute_mail_template_fields")
                .help("Names of the recipients"),
            FieldDef::char("recipient_cc_names")
                .string("Recipient Cc Names")
                .compute("_compute_mail_template_fields")
                .help("Names of the Cc recipients"),
            // Extra fields info generated by _generate_template
            FieldDef::many2many("partner_ids", "res.partner", "", "", "")
                .string("Recipients To")
                .compute("_compute_mail_template_fields"),
            FieldDef::many2many("partner_cc_ids", "res.partner", "", "", "")
                .string("Recipients Cc")
                .compute("_compute_mail_template_fields"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("_selection_target_model", _selection_target_model).model(),
            // @api.model
            Method::new("_selection_languages", _selection_languages).model(),
            // @api.depends('model_id')
            Method::new("_compute_no_record", _compute_no_record).depends(&["model_id"]),
            // @api.depends('lang', 'resource_ref')
            Method::new("_compute_mail_template_fields", _compute_mail_template_fields)
                .depends(&["lang", "resource_ref"]),
            // @api.depends('attachment_ids')
            Method::new("_compute_has_attachments", _compute_has_attachments)
                .depends(&["attachment_ids"]),
            // @api.depends('lang')
            Method::new(
                "_compute_has_several_languages_installed",
                _compute_has_several_languages_installed,
            )
            .depends(&["lang"]),
            // @api.autovacuum
            Method::new("_gc_preview_attachments", _gc_preview_attachments).autovacuum(true),
            // @api.depends('mail_template_id')
            Method::new("_compute_resource_ref", _compute_resource_ref)
                .depends(&["mail_template_id"]),
            Method::new("_set_mail_attributes", _set_mail_attributes),
        ]
    }
}

method! {
    /// `_selection_target_model(self)` (mail_template_preview.py:25),
    /// `@api.model`: the selectable models of `resource_ref`.
    pub(crate) async fn _selection_target_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // [(model.model, model.name) for model in self.env['ir.model'].sudo().search([])]
        let models = recs.model("ir.model").sudo(true).search(&v!([]), 0, None, None).await?;
        let mut pairs = Vec::with_capacity(models.len());
        for model in models.iter() {
            let technical_name = model.get("model").await?;
            let name = model.get("name").await?;
            pairs.push(Value::Tuple(vec![technical_name, name]));
        }
        Ok(Ret::Value(Value::from_vec(pairs)))
    }
}

method! {
    /// `_selection_languages(self)` (mail_template_preview.py:29),
    /// `@api.model`.
    pub(crate) async fn _selection_languages(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // return self.env['res.lang'].get_installed()
        Ok(Ret::Value(ret_value(
            recs.model("res.lang").call("get_installed", &[], &Object::new()).await?,
            "res.lang.get_installed",
        )?))
    }
}

method! {
    /// `_compute_no_record(self)` (mail_template_preview.py:67),
    /// `@api.depends('model_id')`.
    pub(crate) async fn _compute_no_record(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // for preview, preview_sudo in zip(self, self.sudo()):
        let sudo_recs = recs.sudo(true);
        for (preview, preview_sudo) in recs.iter().zip(sudo_recs.iter()) {
            let model_id = preview_sudo.recs("model_id").await?;
            // preview.no_record = not model_id or not self.env[model_id.model].search_count([])
            let no_record = if model_id.is_empty() {
                true
            } else {
                let model = model_id.get("model").await?;
                let Some(model) = model.as_str() else {
                    return Err(OdooError::internal(
                        "mail.template.preview: model_id.model should hold a model name",
                    ));
                };
                model_of(&preview, model)?.search_count(&v!([]), None).await? == 0
            };
            preview.set("no_record", Value::from(no_record)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_mail_template_fields(self)` (mail_template_preview.py:73),
    /// `@api.depends('lang', 'resource_ref')`: preview the mail template
    /// (body, subject, ...) depending of the language and the record
    /// reference, more precisely the record id for the defined model of the
    /// mail template. If no record id is selectable/set, the
    /// inline_template placeholders won't be replace in the display
    /// information.
    pub(crate) async fn _compute_mail_template_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for preview in recs.iter() {
            let mut error_msg = Value::Bool(false);
            // mail_template = preview.mail_template_id.with_context(lang=preview.lang)
            let preview_lang = preview.get("lang").await?;
            let mail_template = preview
                .recs("mail_template_id")
                .await?
                .with_context(vals! {"lang": preview_lang.clone()});
            // `if not preview.resource_ref or not preview.resource_ref.id:` —
            // the port keeps the Reference value as the "model,id" string of
            // the record; no parsable reference means no record
            let resource_ref = preview.get("resource_ref").await?;
            let Some((_ref_model, ref_id)) = odoo_orm::fields_reference::reference_parse(&resource_ref) else {
                // preview._set_mail_attributes(); preview.error_msg = False
                preview.call("_set_mail_attributes", &[], &vals! {"values": Value::Null}).await?;
                preview.set("error_msg", Value::Bool(false)).await?;
                continue;
            };
            // try: mail_values = ... except (ValueError, UserError) as user_error: ...
            match generate_mail_values(&preview, &mail_template, &preview_lang, ref_id).await {
                Ok(mail_values) => {
                    // preview._set_mail_attributes(values=mail_values)
                    preview
                        .call(
                            "_set_mail_attributes",
                            &[],
                            &vals! {"values": Value::Object(mail_values)},
                        )
                        .await?;
                }
                Err(user_error)
                    if user_error.is_user_error() || matches!(user_error, OdooError::Internal(_)) =>
                {
                    // preview._set_mail_attributes(); error_msg = user_error.args[0]
                    preview.call("_set_mail_attributes", &[], &vals! {"values": Value::Null}).await?;
                    error_msg = user_error.args().first().cloned().unwrap_or(Value::Bool(false));
                }
                Err(err) => return Err(err),
            }
            preview.set("error_msg", error_msg).await?;
        }
        Ok(Ret::None)
    }
}

/// The body of the `try:` of `_compute_mail_template_fields`
/// (mail_template_preview.py:85-150): generate the template mail values for
/// the referenced record and link the generated attachments.
async fn generate_mail_values(
    preview: &Records,
    mail_template: &Records,
    preview_lang: &Value,
    ref_id: i64,
) -> OdooResult<Object> {
    // mail_values = mail_template.with_context(template_preview_lang=preview.lang)
    //     ._generate_template([preview.resource_ref.id], preview._MAIL_TEMPLATE_FIELDS
    // )[preview.resource_ref.id]
    let template = mail_template.with_context(vals! {"template_preview_lang": preview_lang.clone()});
    let ret = template
        .call(
            "_generate_template",
            &[
                v!([ref_id]),
                Value::from_vec(MAIL_TEMPLATE_FIELDS.iter().map(|field| Value::from(*field)).collect::<Vec<_>>()),
            ],
            &Object::new(),
        )
        .await?;
    let results = ret_object(ret, "mail.template._generate_template")?;
    let mail_values = results
        .get(&ref_id.to_string())
        .cloned()
        .ok_or_else(|| {
            OdooError::internal(format!(
                "_generate_template returned no values for res_id {ref_id}"
            ))
        })?
        .as_object()
        .cloned()
        .ok_or_else(|| OdooError::internal("_generate_template returned no values dict"))?;

    if mail_template.get("email_layout_xmlid").await?.is_truthy() {
        // Python renders the layout around a preview-only mail.message built
        // with `new(msg_vals)`, then walks the notify chain of mail.thread.
        // The notify chain passes messages as database ids only, so the
        // unsaved record cannot travel through the dynamic-call boundary.
        todo!(
            "TODO(port): mail_template_preview.py:90-139 uses mail.message.new + \
             _notify_get_recipients/_notify_get_classified_recipients_iterator/\
             _notify_by_email_render_layout (unit mail-mdl-mail_thread_4): the unsaved \
             mail.message record cannot cross the dynamic-call boundary (ids only)"
        );
    }

    // Link attachments generated by _generate_template
    // if mail_values['attachments']: mail_values['attachment_ids'] += ...create(...).ids
    let attachments = mail_values
        .get("attachments")
        .cloned()
        .ok_or_else(|| OdooError::internal("KeyError: 'attachments'"))?;
    if attachments.is_truthy() {
        let mut vals_list: Vec<Object> = Vec::new();
        for attachment in attachments.as_slice().unwrap_or(&[]) {
            let Some(attachment) = attachment.as_slice() else {
                return Err(OdooError::internal(
                    "_generate_template attachments should be (name, datas) pairs",
                ));
            };
            let attach_fname = attachment
                .first()
                .map(|name| name.to_string())
                .unwrap_or_default();
            let attach_datas = attachment.get(1).cloned().unwrap_or(Value::Bool(false));
            vals_list.push(vals! {
                "name": attach_fname,
                "raw": attach_datas,
                "res_model": "mail.template.preview",
                "res_id": db_id(&preview.id()?)?,
                "type": "binary",
            });
        }
        let created = preview.env().model("ir.attachment").create(vals_list).await?;
        let mut attachment_ids = mail_values
            .get("attachment_ids")
            .and_then(Value::as_slice)
            .map(<[Value]>::to_vec)
            .ok_or_else(|| OdooError::internal("KeyError: 'attachment_ids'"))?;
        attachment_ids.extend(created.int_ids()?.into_iter().map(Value::Int));
        let mut mail_values = mail_values;
        mail_values.insert("attachment_ids".to_string(), Value::from_vec(attachment_ids));
        return Ok(mail_values);
    }
    Ok(mail_values)
}

method! {
    /// `_compute_has_attachments(self)` (mail_template_preview.py:159),
    /// `@api.depends('attachment_ids')`.
    pub(crate) async fn _compute_has_attachments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for preview in recs.iter() {
            // preview.has_attachments = bool(preview.attachment_ids)
            let attachment_ids = preview.recs("attachment_ids").await?;
            preview.set("has_attachments", Value::from(!attachment_ids.is_empty())).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_has_several_languages_installed(self)`
    /// (mail_template_preview.py:164), `@api.depends('lang')`.
    pub(crate) async fn _compute_has_several_languages_installed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for preview in recs.iter() {
            // preview.has_several_languages_installed =
            //     len(preview._fields['lang'].selection(preview)) > 1
            let field = preview.class().get_field("lang")?;
            let FieldArgs::Selection { selection: Some(selection), .. } = &field.args else {
                return Err(OdooError::internal(
                    "mail.template.preview.lang should carry a selection",
                ));
            };
            let length = match selection {
                SelectionSpec::Static(pairs) => pairs.len(),
                SelectionSpec::Method(name) => {
                    let value = ret_value(
                        preview.call(name, &[], &Object::new()).await?,
                        "mail.template.preview._selection_languages",
                    )?;
                    value.len().unwrap_or(0)
                }
            };
            preview.set("has_several_languages_installed", Value::from(length > 1)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_gc_preview_attachments(self)` (mail_template_preview.py:169),
    /// `@api.autovacuum`: remove attachments generated by the preview wizard.
    pub(crate) async fn _gc_preview_attachments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // limit_date = fields.Datetime.subtract(fields.Datetime.now(), days=1)
        let limit_date = odoo_orm::fields_temporal::subtract(
            odoo_orm::fields_temporal::datetime_now(),
            RelativeDelta::days(1),
        )?;
        let limit_date = Value::from(limit_date);
        let domain = v!([
            v!(["res_model", "=", "mail.template.preview"]),
            v!(["create_date", "<", limit_date.clone()]),
            v!(["write_date", "<", limit_date]),
        ]);
        recs.model("ir.attachment").search(&domain, 0, None, None).await?.unlink().await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_resource_ref(self)` (mail_template_preview.py:179),
    /// `@api.depends('mail_template_id')`: the first record of the template
    /// model, as the `resource_ref` "model,id" value.
    pub(crate) async fn _compute_resource_ref(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // to_reset = self.filtered(lambda p: not p.mail_template_id.model)
        let to_reset = recs
            .filtered(|preview| {
                Box::pin(async move {
                    Ok(!preview.recs("mail_template_id").await?.get("model").await?.is_truthy())
                })
            })
            .await?;
        // to_reset.resource_ref = False
        to_reset.set("resource_ref", Value::Bool(false)).await?;
        for preview in recs.difference(&to_reset)?.iter() {
            // mail_template = preview.mail_template_id.sudo(); model = mail_template.model
            let mail_template = preview.recs("mail_template_id").await?.sudo(true);
            let model = mail_template.get("model").await?;
            let Some(model) = model.as_str() else {
                return Err(OdooError::internal(
                    "mail.template.preview: the template should carry a model here",
                ));
            };
            // res = self.env[model].search([], limit=1)
            let res = recs.env().try_model(model)?.search(&v!([]), 0, Some(1), None).await?;
            // preview.resource_ref = f'{model},{res.id}' if res else False
            let value = match res.ids().first() {
                Some(id) => Value::from(format!("{model},{}", db_id(id)?)),
                None => Value::Bool(false),
            };
            preview.set("resource_ref", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_set_mail_attributes(self, values=None)`
    /// (mail_template_preview.py:188): push the (generated) mail values onto
    /// the preview fields; without ``values``, reset them from the template.
    pub(crate) async fn _set_mail_attributes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Option<Value> = p.opt("values")?;
        p.done()?;
        let values = values.filter(|values| values.is_truthy());
        for field in MAIL_TEMPLATE_FIELDS {
            if matches!(field, "partner_to" | "partner_cc" | "report_template_ids") {
                // partner_to and partner_cc are used to generate respectively
                // partner_ids and partner_cc_ids, handled here below
                // report_template_ids generates attachments, no usage here
                continue;
            }
            // field_value = values.get(field, False) if values else self.mail_template_id[field]
            let field_value = match &values {
                Some(values) => values.get(field).cloned().unwrap_or(Value::Bool(false)),
                None => recs.recs("mail_template_id").await?.get(field).await?,
            };
            // self[field] = field_value
            recs.set(field, field_value).await?;
        }
        // self.partner_ids = values.get('partner_ids', False) if values else False
        recs
            .set(
                "partner_ids",
                values
                    .as_ref()
                    .and_then(|values| values.get("partner_ids"))
                    .cloned()
                    .unwrap_or(Value::Bool(false)),
            )
            .await?;
        // self.partner_cc_ids = values.get('partner_cc_ids', False) if values else False
        recs
            .set(
                "partner_cc_ids",
                values
                    .as_ref()
                    .and_then(|values| values.get("partner_cc_ids"))
                    .cloned()
                    .unwrap_or(Value::Bool(false)),
            )
            .await?;
        // self.recipient_names = ", ".join(
        //     [partner.email_formatted or partner.name for partner in self.partner_ids] +
        //     ([values["email_to"]] if values and values.get("email_to") else []))
        let mut names = recipient_names_of(recs, "partner_ids").await?;
        if let Some(values) = &values {
            if let Some(email_to) = values.get("email_to").filter(|value| value.is_truthy()) {
                names.push(email_to.to_string());
            }
        }
        recs.set("recipient_names", names.join(", ")).await?;
        // self.recipient_cc_names = ", ".join(... partner_cc_ids ... email_cc ...)
        let mut cc_names = recipient_names_of(recs, "partner_cc_ids").await?;
        if let Some(values) = &values {
            if let Some(email_cc) = values.get("email_cc").filter(|value| value.is_truthy()) {
                cc_names.push(email_cc.to_string());
            }
        }
        recs.set("recipient_cc_names", cc_names.join(", ")).await?;
        Ok(Ret::None)
    }
}

/// The `[partner.email_formatted or partner.name for partner in
/// self.<field>]` list of `_set_mail_attributes`.
async fn recipient_names_of(recs: &Records, field: &str) -> OdooResult<Vec<String>> {
    let partners = recs.recs(field).await?;
    let mut names: Vec<String> = Vec::new();
    for partner in partners.iter() {
        let email = partner.get("email_formatted").await?;
        if email.is_truthy() {
            names.push(email.to_string());
        } else {
            names.push(partner.get("name").await?.to_string());
        }
    }
    Ok(names)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::MethodSpec;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = MailTemplatePreview;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.template.preview"));
        assert_eq!(meta.description.as_deref(), Some("Email Template Preview"));
        assert!(meta.transient);
    }

    #[test]
    fn test_mail_template_fields_match_the_python_constant() {
        assert_eq!(
            MAIL_TEMPLATE_FIELDS,
            [
                "attachment_ids",
                "body_html",
                "subject",
                "email_cc",
                "email_from",
                "email_to",
                "partner_to",
                "partner_cc",
                "report_template_ids",
                "reply_to",
                "scheduled_date",
            ]
        );
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailTemplatePreview.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "mail_template_id",
                "model_id",
                "resource_ref",
                "lang",
                "no_record",
                "error_msg",
                "subject",
                "email_from",
                "email_to",
                "email_cc",
                "reply_to",
                "scheduled_date",
                "body_html",
                "attachment_ids",
                "has_attachments",
                "has_several_languages_installed",
                "recipient_names",
                "recipient_cc_names",
                "partner_ids",
                "partner_cc_ids",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // mail_template_id = fields.Many2one('mail.template', string='Related Mail Template', required=True)
        let mail_template_id = field("mail_template_id");
        assert_eq!(mail_template_id.comodel(), Some("mail.template"));
        assert_eq!(mail_template_id.string.as_deref(), Some("Related Mail Template"));
        assert_eq!(mail_template_id.required, Some(true));
        // model_id = fields.Many2one('ir.model', string='Targeted model', related="mail_template_id.model_id")
        let model_id = field("model_id");
        assert_eq!(model_id.comodel(), Some("ir.model"));
        assert_eq!(model_id.string.as_deref(), Some("Targeted model"));
        assert_eq!(model_id.related.as_deref(), Some("mail_template_id.model_id"));
        // resource_ref = fields.Reference(string='Record', compute='_compute_resource_ref',
        //     compute_sudo=False, readonly=False, selection='_selection_target_model', store=True)
        let resource_ref = field("resource_ref");
        assert_eq!(resource_ref.ty, FieldType::Reference);
        assert_eq!(resource_ref.string.as_deref(), Some("Record"));
        assert_eq!(resource_ref.compute.as_ref().and_then(MethodSpec::as_name), Some("_compute_resource_ref"));
        assert_eq!(resource_ref.compute_sudo, Some(false));
        assert_eq!(resource_ref.readonly, Some(false));
        assert_eq!(resource_ref.store, Some(true));
        let FieldArgs::Selection { selection, .. } = &resource_ref.args else {
            panic!("resource_ref carries a selection");
        };
        assert_eq!(
            selection.as_ref().and_then(|spec| match spec {
                SelectionSpec::Method(name) => Some(*name),
                SelectionSpec::Static(_) => None,
            }),
            Some("_selection_target_model"),
        );
        // lang = fields.Selection(_selection_languages, string='Template Preview Language',
        //     default=lambda self: self.env.user.lang)
        let lang = field("lang");
        assert_eq!(lang.ty, FieldType::Selection);
        assert_eq!(lang.string.as_deref(), Some("Template Preview Language"));
        let FieldArgs::Selection { selection, .. } = &lang.args else {
            panic!("lang carries a selection");
        };
        assert_eq!(
            selection.as_ref().and_then(|spec| match spec {
                SelectionSpec::Method(name) => Some(*name),
                SelectionSpec::Static(_) => None,
            }),
            Some("_selection_languages"),
        );
        // the lambda default: the port carries the DefaultFn closure
        assert!(matches!(lang.default, Some(MethodSpec::Default(_))));
        // no_record = fields.Boolean('No Record', compute='_compute_no_record')
        let no_record = field("no_record");
        assert_eq!(no_record.ty, FieldType::Boolean);
        assert_eq!(no_record.string.as_deref(), Some("No Record"));
        assert_eq!(no_record.compute.as_ref().and_then(MethodSpec::as_name), Some("_compute_no_record"));
        // error_msg = fields.Char('Error Message', compute='_compute_mail_template_fields')
        let error_msg = field("error_msg");
        assert_eq!(error_msg.ty, FieldType::Char);
        assert_eq!(error_msg.string.as_deref(), Some("Error Message"));
        // body_html = fields.Html('Body', compute=..., sanitize=False)
        let body_html = field("body_html");
        assert_eq!(body_html.ty, FieldType::Html);
        assert_eq!(body_html.string.as_deref(), Some("Body"));
        let FieldArgs::Html { sanitize, .. } = &body_html.args else {
            panic!("body_html is an Html field");
        };
        assert_eq!(sanitize, &Some(SanitizeSpec::Bool(false)));
        // attachment_ids = fields.Many2many('ir.attachment', string='Attachments', compute=...)
        let attachment_ids = field("attachment_ids");
        assert_eq!(attachment_ids.comodel(), Some("ir.attachment"));
        assert_eq!(attachment_ids.string.as_deref(), Some("Attachments"));
        // has_attachments / has_several_languages_installed: computed booleans
        assert!(field("has_attachments").string.is_none());
        assert!(field("has_several_languages_installed").string.is_none());
        // recipient_names = fields.Char('Recipient Names', compute=..., help="Names of the recipients")
        let recipient_names = field("recipient_names");
        assert_eq!(recipient_names.string.as_deref(), Some("Recipient Names"));
        assert_eq!(recipient_names.help.as_deref(), Some("Names of the recipients"));
        // partner_ids = fields.Many2many('res.partner', string='Recipients To', compute=...)
        let partner_ids = field("partner_ids");
        assert_eq!(partner_ids.comodel(), Some("res.partner"));
        assert_eq!(partner_ids.string.as_deref(), Some("Recipients To"));
        // partner_cc_ids = fields.Many2many('res.partner', string='Recipients Cc', compute=...)
        let partner_cc_ids = field("partner_cc_ids");
        assert_eq!(partner_cc_ids.comodel(), Some("res.partner"));
        assert_eq!(partner_cc_ids.string.as_deref(), Some("Recipients Cc"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailTemplatePreview.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_selection_target_model",
                "_selection_languages",
                "_compute_no_record",
                "_compute_mail_template_fields",
                "_compute_has_attachments",
                "_compute_has_several_languages_installed",
                "_gc_preview_attachments",
                "_compute_resource_ref",
                "_set_mail_attributes",
            ]
        );
        // @api.model
        let selection_target = methods.iter().find(|m| m.name == "_selection_target_model").unwrap();
        assert!(selection_target.flags.model);
        let selection_languages = methods.iter().find(|m| m.name == "_selection_languages").unwrap();
        assert!(selection_languages.flags.model);
        // @api.depends(...)
        let no_record = methods.iter().find(|m| m.name == "_compute_no_record").unwrap();
        assert_eq!(no_record.flags.depends, vec!["model_id"]);
        let compute = methods.iter().find(|m| m.name == "_compute_mail_template_fields").unwrap();
        assert_eq!(compute.flags.depends, vec!["lang", "resource_ref"]);
        let has_attachments = methods.iter().find(|m| m.name == "_compute_has_attachments").unwrap();
        assert_eq!(has_attachments.flags.depends, vec!["attachment_ids"]);
        let several_langs = methods
            .iter()
            .find(|m| m.name == "_compute_has_several_languages_installed")
            .unwrap();
        assert_eq!(several_langs.flags.depends, vec!["lang"]);
        let resource_ref = methods.iter().find(|m| m.name == "_compute_resource_ref").unwrap();
        assert_eq!(resource_ref.flags.depends, vec!["mail_template_id"]);
        // @api.autovacuum (a private method)
        let gc = methods.iter().find(|m| m.name == "_gc_preview_attachments").unwrap();
        assert!(gc.flags.autovacuum);
    }
}
