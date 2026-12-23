//! Port of the ownership fix, the render checks and the CRUD overrides /
//! actions of `MailTemplate`
//! (`odoo/addons/mail/models/mail_template.py`, unit mail-mdl-mail_template).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::model_class::MethodChain;
use odoo_orm::prelude::*;

use super::{ret_object, ret_records};

/// The dynamic field names of `_get_dynamic_field_names` (mail_template.py:245).
pub(crate) const DYNAMIC_FIELD_NAMES: [&str; 10] = [
    "body_html",
    "email_cc",
    "email_from",
    "email_to",
    "lang",
    "partner_cc",
    "partner_to",
    "reply_to",
    "scheduled_date",
    "subject",
];

method! {
    /// `_fix_attachment_ownership(self)` (mail_template.py:205).
    pub(crate) async fn _fix_attachment_ownership(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            // Python: `record.attachment_ids.write({'res_model': record._name, 'res_id': record.id})`
            record
                .recs("attachment_ids")
                .await?
                .write(vals! {
                    "res_model": Value::from(record.model_name()),
                    "res_id": super::id_or_false(&record)?,
                })
                .await?;
        }
        // Python: `return self`
        Ok(ret_records_self(recs))
    }
}

/// Python `return self`: the recordset itself.
fn ret_records_self(recs: &Records) -> Ret {
    Ret::Records(recs.clone())
}

method! {
    /// `_check_abstract_models(self, vals_list)` (mail_template.py:210).
    pub(crate) async fn _check_abstract_models(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        // Python: `model_names = self.sudo().env['ir.model'].browse(filter(None, (
        //              vals.get('model_id') for vals in vals_list))).mapped('model')`
        let mut model_ids: Vec<Id> = Vec::new();
        for vals in vals_list.as_slice().unwrap_or_default() {
            if let Some(model_id) = vals.get("model_id").and_then(Value::as_i64) {
                model_ids.push(Id::Db(model_id));
            }
        }
        let model_names = recs
            .model("ir.model")
            .browse(model_ids)
            .mapped("model")
            .await?;
        for model in &model_names {
            let Some(model_name) = model.as_str() else { continue };
            // Python: `if self.env[model]._abstract: raise ValidationError(...)`
            if recs
                .env()
                .registry()
                .get(model_name)
                .is_some_and(|class| class.meta.abstract_)
            {
                return Err(OdooError::validation(format!(
                    "You may not define a template on an abstract model: {model_name}"
                )));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_can_be_rendered(self, fnames=None, render_options=None)`
    /// (mail_template.py:218).
    pub(crate) async fn _check_can_be_rendered(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fnames: Option<Vec<String>> = p.opt("fnames")?;
        let render_options: Option<Value> = p.opt("render_options")?;
        p.done()?;
        let dynamic_fnames = DYNAMIC_FIELD_NAMES.to_vec();
        for template in recs.iter() {
            // Python: `model = template.sudo().model_id.model`
            let model = template.sudo(true).recs("model_id").await?.get("model").await?;
            let Some(model) = model.as_str().filter(|model| !model.is_empty()) else {
                // Python: `if not model: return`
                return Ok(Ret::None);
            };
            // Python: `record = template.env[model].search([], limit=1)`
            let record = recs.env().model(model).search(&v!([]), 0, Some(1), None).await?;
            if record.is_empty() {
                // Python: `if not record: return`
                return Ok(Ret::None);
            }

            // Python: `fnames = fnames & dynamic_fnames if fnames else dynamic_fnames`
            let to_check: Vec<&str> = match &fnames {
                Some(fnames) => dynamic_fnames
                    .iter()
                    .filter(|dynamic| fnames.iter().any(|fname| fname == *dynamic))
                    .copied()
                    .collect(),
                None => dynamic_fnames.clone(),
            };
            for fname in to_check {
                // Python: `try: template._render_field(fname, record.ids, options=render_options)`
                let render_args = [Value::from(fname), super::rec_ids_value(&record)?];
                let render_kwargs = match &render_options {
                    Some(options) => vals! {"options": options.clone()},
                    None => Object::new(),
                };
                let render = template.call("_render_field", &render_args, &render_kwargs);
                if let Err(e) = render.await {
                    log::error!(
                        target: super::LOGGER_NAME,
                        "Error while checking if template can be rendered for field {fname}: {e}"
                    );
                    let error_details = e.to_string();
                    return Err(OdooError::validation(format!(
                        "Oops! We couldn't save your template due to an issue.\n\nError: {error_details}\n\nCorrect it and try again."
                    )));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_dynamic_field_names(self)` (mail_template.py:245).
    pub(crate) async fn _get_dynamic_field_names(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(Value::from_vec(
            DYNAMIC_FIELD_NAMES.iter().map(|name| Value::from(*name)).collect::<Vec<_>>(),
        )))
    }
}

method! {
    /// `create(self, vals_list)` (mail_template.py:259), `@api.model_create_multi`.
    pub(crate) async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        _check_abstract_models_impl(recs, &[vals_list.clone()], &vals_list_kwargs(&vals_list)).await?;
        // Python: `records = super().create(vals_list)`
        let records = ret_records(cx.call_super(recs, &[vals_list], kwargs).await?, recs, "super().create()")?;
        // Python: `records._check_can_be_rendered(fnames=None)`
        records.call("_check_can_be_rendered", &[], &vals! {"fnames": null}).await?;
        // Python: `records._fix_attachment_ownership()`
        records.call("_fix_attachment_ownership", &[], &Object::new()).await?;
        Ok(ret_records_self(&records))
    }
}

/// The `vals_list` keyword of the internal `_check_abstract_models` call.
fn vals_list_kwargs(vals_list: &Value) -> Object {
    vals! {"vals_list": vals_list.clone()}
}

method! {
    /// `write(self, vals)` (mail_template.py:267).
    pub(crate) async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        // Python: `self._check_abstract_models([vals])`
        let vals_list = v!([Value::Object(vals.clone())]);
        _check_abstract_models_impl(recs, &[vals_list.clone()], &vals_list_kwargs(&vals_list)).await?;
        // Python: `super().write(vals)`
        cx.call_super(recs, &[Value::Object(vals.clone())], kwargs).await?;
        // Python: `self._check_can_be_rendered(
        //     fnames=vals.keys() if {'model', 'model_id'}.isdisjoint(vals.keys()) else None)`
        let touches_model = vals.contains_key("model") || vals.contains_key("model_id");
        let render_kwargs = if touches_model {
            // Python fnames=None: check all the dynamic fields
            Object::new()
        } else {
            vals! {"fnames": Value::from_vec(
                vals.keys().map(|key| Value::from(key.as_str())).collect::<Vec<_>>()
            )}
        };
        recs.call("_check_can_be_rendered", &[], &render_kwargs).await?;
        // Python: `self._fix_attachment_ownership()`
        recs.call("_fix_attachment_ownership", &[], &Object::new()).await?;
        // Python: `return True`
        Ok(Ret::Value(Value::Bool(true)))
    }
}

/// The body of `_check_abstract_models` shared by `create` and `write` (the
/// `vals_list` argument in its Python shape).
async fn _check_abstract_models_impl(
    recs: &Records,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<()> {
    let func = _check_abstract_models;
    let chain = Arc::new(MethodChain::from_methods(Vec::new()));
    func(recs, args, kwargs, &mut MethodCtx::new(chain, 0)).await?;
    Ok(())
}

method! {
    /// `unlink(self)` (mail_template.py:274).
    pub(crate) async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.unlink_action()`
        recs.call("unlink_action", &[], &Object::new()).await?;
        // Python: `return super(MailTemplate, self).unlink()`
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `copy(self, default=None)` (mail_template.py:278).
    pub(crate) async fn copy(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default: Option<Object> = p.opt("default")?;
        p.done()?;
        let mut default = default.unwrap_or_default();
        let copy_attachments = !default.contains_key("attachment_ids");
        if copy_attachments {
            default.insert("attachment_ids".to_string(), Value::Bool(false));
        }
        // Python: `copies = super().copy(default=default)`
        let copies = ret_records(cx.call_super(recs, &[Value::Object(default.clone())], kwargs).await?, recs, "super().copy()")?;

        if copy_attachments {
            for (copy, original) in copies.iter().zip(recs.iter()) {
                // copy attachments, to avoid ownership / ACLs issue
                // anyway filestore should keep a single reference to content
                if original.recs("attachment_ids").await?.is_empty() {
                    continue;
                }
                let mut link_commands = Vec::new();
                let attachments = original.recs("attachment_ids").await?;
                for attachment in attachments.iter() {
                    // Python: `attachment.copy(default={'res_id': copy.id, 'res_model': original._name})`
                    let att_copy = ret_records(
                        attachment
                            .call(
                                "copy",
                                &[],
                                &vals! {"default": vals! {"res_id": super::id_or_false(&copy)?, "res_model": Value::from(original.model_name())}},
                            )
                            .await?,
                        &recs.env().model("ir.attachment"),
                        "ir.attachment.copy()",
                    )?;
                    link_commands.push(v!([4, super::id_or_false(&att_copy)?]));
                }
                copy.write(vals! {"attachment_ids": Value::from_vec(link_commands)}).await?;
            }
        }
        Ok(Ret::Records(copies))
    }
}

method! {
    /// `unlink_action(self)` (mail_template.py:299).
    pub(crate) async fn unlink_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            if template.recs("ref_ir_act_window").await?.is_empty() {
                continue;
            }
            // Python: `template.ref_ir_act_window.unlink()`
            template.recs("ref_ir_act_window").await?.unlink().await?;
        }
        // Python: `return True`
        Ok(Ret::Value(Value::Bool(true)))
    }
}

method! {
    /// `create_action(self)` (mail_template.py:305).
    pub(crate) async fn create_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `view = self.env.ref('mail.email_compose_message_wizard_form')`
        let view = recs
            .env()
            .ref_("mail.email_compose_message_wizard_form", true)
            .await?
            .ok_or_else(|| OdooError::internal("mail.email_compose_message_wizard_form not found"))?;
        for template in recs.iter() {
            let model = template.get("model").await?;
            let context = vals! {
                "default_composition_mode": "mass_mail",
                "default_model": model.clone(),
                "default_template_id": super::id_or_false(&template)?,
            };
            // Python: `button_name = _('Send Mail (%s)', template.name)`
            let button_name = format!("Send Mail ({})", template.get("name").await?);
            // Python: `'context': repr(context)` — the Python dict repr of the
            // context (the port renders it with `Value::py_repr`).
            let action = ret_records(
                recs.model("ir.actions.act_window")
                    .call(
                        "create",
                        &[vals! {
                            "name": Value::from(button_name),
                            "type": "ir.actions.act_window",
                            "res_model": "mail.compose.message",
                            "context": Value::Object(context.clone()).py_repr(),
                            "view_mode": "form,list",
                            "view_id": super::id_or_false(&view)?,
                            "target": "new",
                            "binding_model_id": super::id_or_false(&template.sudo(true).recs("model_id").await?)?,
                        }.into()],
                        &Object::new(),
                    )
                    .await?,
                &recs.model("ir.actions.act_window"),
                "ir.actions.act_window.create()",
            )?;
            // Python: `template.write({'ref_ir_act_window': action.id})`
            template.write(vals! {"ref_ir_act_window": super::id_or_false(&action)?}).await?;
        }
        // Python: `return True`
        Ok(Ret::Value(Value::Bool(true)))
    }
}

method! {
    /// `action_open_mail_preview(self)` (mail_template.py:329).
    pub(crate) async fn action_open_mail_preview(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `action = self.env.ref('mail.mail_template_preview_action')._get_action_dict()`
        let preview_action = recs
            .env()
            .ref_("mail.mail_template_preview_action", true)
            .await?
            .ok_or_else(|| OdooError::internal("mail.mail_template_preview_action not found"))?;
        let mut action = ret_object(
            preview_action.call("_get_action_dict", &[], &Object::new()).await?,
            "_get_action_dict",
        )?;
        // Python: `action.update({'name': _('Template Preview: "%(template_name)s"',
        //              template_name=self.name)})`
        let name = format!(
            "Template Preview: \"{}\"",
            recs.get("name").await?.to_string()
        );
        action.insert("name".to_string(), Value::from(name));
        Ok(Ret::Value(Value::Object(action)))
    }
}
