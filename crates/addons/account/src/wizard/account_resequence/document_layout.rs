//! Port of `odoo/addons/account/wizard/base_document_layout.py` (unit
//! account-wiz-account_resequence): `BaseDocumentLayout`, the extension of
//! `base.document.layout` (the web addon's wizard, unit web-extensions) with
//! the invoice-specific preview.
//!
//! The fields `partner_id`, `company_id`, `report_layout_id`, `preview` and
//! the `document_layout_save` / `_get_render_information` /
//! `_onchange_company_id` / `_get_asset_style` / `create` / `write` base
//! implementations are inherited from `base.document.layout` and reached
//! through `cx.call_super(...)`, on the recordsets the Python source passes to
//! `super(Class, records)` (`cx.call_super` takes the recordset to run on).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::{call_recs, ids_of_value, m2o_id_value, py_or, rec_ids_value, ret_object, ret_value};

// ---------------------------------------------------------------------------
// The company fields the layout wizard moves to `res.company`
// (base_document_layout.py:4-16).
// ---------------------------------------------------------------------------

/// `ACCOUNT_DOCUMENT_LAYOUT_COMPANY_FIELDS` (base_document_layout.py:4).
const ACCOUNT_DOCUMENT_LAYOUT_COMPANY_FIELDS: &[&str] = &[
    "logo",
    "report_header",
    "report_footer",
    "company_details",
    "paperformat_id",
    "font",
    "primary_color",
    "secondary_color",
    "report_tables_id",
    "qr_code",
    "vat",
];

// ---------------------------------------------------------------------------
// `BaseDocumentLayout` (base_document_layout.py:19-258).
// ---------------------------------------------------------------------------

/// `class BaseDocumentLayout(models.TransientModel)` (base_document_layout.py:19):
/// `_inherit = 'base.document.layout'` — a pure extension of the web addon's
/// wizard.
pub struct BaseDocumentLayout;

impl ModelDef for BaseDocumentLayout {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["base.document.layout"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::boolean("from_invoice"),
            FieldDef::boolean("qr_code").related("company_id.qr_code").readonly(false),
            FieldDef::char("vat").related("company_id.vat").readonly(false),
            FieldDef::char("account_number")
                .compute("_compute_account_number")
                .inverse("_inverse_account_number"),
            FieldDef::char("country_code").related("company_id.account_fiscal_country_id.code"),
            FieldDef::boolean("can_configure_later").compute("_compute_can_configure_later"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_check_company_access", _check_company_access),
            Method::new("_get_accessible_preview_move", _get_accessible_preview_move),
            Method::new("document_layout_save", document_layout_save),
            Method::new("_get_preview_template", _get_preview_template),
            Method::new("_get_render_information", _get_render_information),
            Method::new("_is_account_layout_configurator", _is_account_layout_configurator),
            Method::new("_compute_account_number", _compute_account_number)
                .depends(&["partner_id", "account_number"]),
            // EXTENDS 'web'
            Method::new("_compute_preview", _compute_preview).depends(&["qr_code", "account_number"]),
            Method::new("_compute_can_configure_later", _compute_can_configure_later)
                .depends_context(&["can_configure_later"]),
            Method::new("_inverse_account_number", _inverse_account_number),
            Method::new("_extract_company_layout_vals", _extract_company_layout_vals).model(),
            Method::new("_onchange_company_id", _onchange_company_id).onchange(&["company_id"]),
            Method::new("_get_asset_style", _get_asset_style),
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("action_configure_later", action_configure_later),
        ]
    }
}

method! {
    /// `_check_company_access(self, companies)` (base_document_layout.py:29);
    /// `companies` travels as ids.
    pub async fn _check_company_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let companies: Value = p.get("companies", Value::Bool(false))?;
        p.done()?;
        // `allowed_company_ids = self.env.companies.ids`
        let allowed = recs.env().companies().await?;
        let companies = recs.model("res.company").browse(ids_of_value(&companies));
        let forbidden = companies.is_empty()
            || companies
                .ids()
                .iter()
                .any(|id| !allowed.ids().iter().any(|allowed_id| allowed_id == id));
        if forbidden {
            // `self.env._("You cannot configure the document layout for this company.")`
            return Err(OdooError::access("You cannot configure the document layout for this company."));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_accessible_preview_move(self)` (base_document_layout.py:39):
    /// the active invoice when the current user may read it.
    pub async fn _get_accessible_preview_move(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let context = recs.env().context();
        if context.opt_string("active_model")?.unwrap_or_default() != "account.move"
            || !context.get("active_id").is_some_and(|value| value.is_truthy())
        {
            return Ok(recs.model("account.move").into());
        }
        let active_id = context.get("active_id").cloned().unwrap_or(Value::Bool(false));
        let invoice = recs.model("account.move").browse(ids_of_value(&active_id)).exists().await?;
        if invoice.is_empty() {
            return Err(OdooError::access("You cannot preview this invoice."));
        }
        invoice.check_access("read").await?;
        // `if move.company_id != self.company_id:`
        if invoice.recs("company_id").await? != recs.recs("company_id").await? {
            return Err(OdooError::access("You cannot preview this invoice."));
        }
        Ok(invoice.into())
    }
}

method! {
    /// `document_layout_save(self)` (base_document_layout.py:59): save layout
    /// and onboarding step progress, return super() result.
    pub async fn document_layout_save(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut res = ret_object(cx.call_super(recs, args, kwargs).await?, "document_layout_save")?;
        // `if step := self.env.ref('account.onboarding_onboarding_step_base_document_layout', raise_if_not_found=False):`
        if let Some(step) = recs.env().ref_("account.onboarding_onboarding_step_base_document_layout", false).await? {
            for company_id in recs.recs("company_id").await?.iter() {
                // Account users cannot write the technical onboarding progress records so we must use sudo.
                step.sudo(true).with_company(&company_id).await?.call("action_set_just_done", &[], &Object::new()).await?;
            }
            // When we finish the configuration of the layout, we want the dialog size to be reset to large
            // which is the default behaviour.
            if res.get("context").is_some_and(|value| value.is_truthy()) {
                if let Some(context) = res.get_mut("context").and_then(Value::as_object_mut) {
                    context.insert("dialog_size".to_string(), v!("large"));
                }
            }
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `_get_preview_template(self)` (base_document_layout.py:72).
    pub async fn _get_preview_template(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let context = recs.env().context();
        if context.opt_string("active_model")?.unwrap_or_default() == "account.move"
            && context.get("active_id").is_some_and(|value| value.is_truthy())
        {
            return Ok(Ret::Value(v!("account.report_invoice_wizard_iframe")));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_get_render_information(self, styles)` (base_document_layout.py:80);
    /// the `'o'` entry travels as ids (a `Records` cannot travel inside a
    /// `Value`).
    pub async fn _get_render_information(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        // the Python parameter is `styles`; the base implementation uses it
        let _styles: Value = p.get("styles", Value::Bool(false))?;
        p.done()?;
        let mut res = ret_object(cx.call_super(recs, args, kwargs).await?, "_get_render_information")?;
        let context = recs.env().context();
        if context.opt_string("active_model")?.unwrap_or_default() == "account.move" {
            if let Some(active_id) = context.get("active_id").filter(|value| value.is_truthy()) {
                // `res['o'] = self.env['account.move'].browse(active_id)`
                res.insert(
                    "o".to_string(),
                    Value::from_vec(ids_of_value(active_id).iter().map(|id| id.to_value()).collect::<Vec<_>>()),
                );
            }
        }
        let template = ret_value(recs.call("_get_preview_template", &[], &Object::new()).await?, "_get_preview_template")?;
        if template.as_str() == Some("web.report_invoice_wizard_preview")
            || template.as_str() == Some("account.report_invoice_wizard_iframe")
        {
            res.insert("qr_code".to_string(), recs.get("qr_code").await?);
            res.insert("account_number".to_string(), recs.get("account_number").await?);
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `_is_account_layout_configurator(self)` (base_document_layout.py:100).
    pub async fn _is_account_layout_configurator(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let configurator = recs
            .env()
            .context()
            .get("account_document_layout_configurator")
            .is_some_and(Value::is_truthy);
        // `self.env.user.has_group('account.group_account_basic')`
        let in_group = ret_value(
            recs.env()
                .user()
                .call("has_group", &[v!("account.group_account_basic")], &Object::new())
                .await?,
            "res.users.has_group",
        )?
        .is_truthy();
        Ok(Ret::Value(Value::from(configurator && in_group)))
    }
}

method! {
    /// `_compute_account_number(self)` (base_document_layout.py:107),
    /// `@api.depends('partner_id', 'account_number')`.
    pub async fn _compute_account_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let bank_ids = record.recs("partner_id").await?.recs("bank_ids").await?;
            let account_number = if !bank_ids.is_empty() {
                // `record.partner_id.bank_ids[0].account_number or ''`
                super::py_or(&bank_ids.at(0)?.get("account_number").await?, &Value::from(""))
            } else {
                Value::from("")
            };
            record.set("account_number", account_number).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_preview(self)` (base_document_layout.py:115),
    /// `@api.depends('qr_code', 'account_number')` — EXTENDS 'web':
    /// re-trigger preview rendering when invoice-specific fields change.
    pub async fn _compute_preview(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Safely route any non-account wizards to the base method.
        let non_account_wizards = recs
            .filtered(|wizard| {
                Box::pin(async move {
                    let is_configurator = ret_value(
                        wizard.call("_is_account_layout_configurator", &[], &Object::new()).await?,
                        "_is_account_layout_configurator",
                    )?;
                    Ok(!is_configurator.is_truthy())
                })
            })
            .await?;
        // `super(BaseDocumentLayout, non_account_wizards)._compute_preview()`
        cx.call_super(&non_account_wizards, args, kwargs).await?;

        // `account_wizards = self - non_account_wizards`
        let account_wizards = recs.difference(&non_account_wizards)?;
        if account_wizards.is_empty() {
            return Ok(Ret::None);
        }

        let styles = ret_value(recs.call("_get_asset_style", &[], &Object::new()).await?, "_get_asset_style")?;
        for wizard in account_wizards.iter() {
            let company = wizard.recs("company_id").await?;
            ret_value(wizard.call("_check_company_access", &[rec_ids_value(&company)?], &Object::new()).await?, "_check_company_access")?;

            if !wizard.get("report_layout_id").await?.is_truthy() {
                wizard.set("preview", Value::Bool(false)).await?;
                continue;
            }

            let mut render_information = ret_object(
                wizard.call("_get_render_information", &[styles.clone()], &Object::new()).await?,
                "_get_render_information",
            )?;
            // `if preview_move := wizard._get_accessible_preview_move():`
            let preview_move = call_recs(
                wizard.call("_get_accessible_preview_move", &[], &Object::new()).await?,
                &recs.model("account.move"),
            );
            if !preview_move.is_empty() {
                render_information.insert("o".to_string(), rec_ids_value(&preview_move)?);
            }

            let template = ret_value(wizard.call("_get_preview_template", &[], &Object::new()).await?, "_get_preview_template")?;
            let rendered = ret_value(
                recs.model("ir.ui.view")
                    .call(
                        "_render_template",
                        &[template],
                        &vals! {"values": Value::Object(render_information)},
                    )
                    .await?,
                "ir.ui.view._render_template",
            )?;
            wizard.set("preview", rendered).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_can_configure_later(self)` (base_document_layout.py:144),
    /// `@api.depends_context('can_configure_later')`.
    pub async fn _compute_can_configure_later(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let can_configure_later = recs.env().context().get("can_configure_later").is_some_and(|value| value.is_truthy());
        for wizard in recs.iter() {
            wizard.set("can_configure_later", Value::Bool(can_configure_later)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_account_number(self)` (base_document_layout.py:149).
    pub async fn _inverse_account_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let partner = record.recs("partner_id").await?;
            let bank_ids = partner.recs("bank_ids").await?;
            let account_number = record.get("account_number").await?;
            if !bank_ids.is_empty() && account_number.is_truthy() {
                let bank = bank_ids.at(0)?;
                if !bank.get("account_number").await?.py_eq(&account_number) {
                    bank.set("allow_out_payment", Value::Bool(false)).await?;
                    bank.set("account_number", account_number.clone()).await?;
                    bank.set("allow_out_payment", Value::Bool(true)).await?;
                }
            } else if account_number.is_truthy() {
                // `record.partner_id.bank_ids += self.env['res.partner.bank']._find_or_create_bank_account(...)`
                let company = record.recs("company_id").await?;
                let created = call_recs(
                    recs.model("res.partner.bank")
                        .call(
                            "_find_or_create_bank_account",
                            &[],
                            &vals! {
                                "account_number": account_number,
                                "partner": rec_ids_value(&partner)?,
                                "allow_company_account_creation": true,
                                "company": rec_ids_value(&company)?,
                            },
                        )
                        .await?,
                    &recs.model("res.partner.bank"),
                );
                let combined = bank_ids.concat_one(&created)?;
                record.set("bank_ids", rec_ids_value(&combined)?).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_extract_company_layout_vals(self, vals)` (base_document_layout.py:165),
    /// `@api.model` — pop the company fields out of ``vals`` (the Python
    /// mutation of the argument) and return the values to write on the
    /// company.
    pub async fn _extract_company_layout_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Value::object())?.as_object().cloned().unwrap_or_default();
        p.done()?;
        Ok(Ret::Value(Value::Object(extract_company_layout_vals(recs, vals).await?)))
    }
}

/// `_extract_company_layout_vals` on a mutable copy of ``vals`` (the Python
/// pops the moved fields from the caller's dict; the internal callers of this
/// unit hand their own copy over, the same way).
async fn extract_company_layout_vals(recs: &Records, mut vals: Object) -> OdooResult<Object> {
    vals.shift_remove("external_report_layout_id");

    let mut company_vals: Object = Object::new();
    for field_name in ACCOUNT_DOCUMENT_LAYOUT_COMPANY_FIELDS {
        if let Some(value) = vals.shift_remove(*field_name) {
            company_vals.insert(field_name.to_string(), value);
        }
    }

    if let Some(report_layout_id) = vals.get("report_layout_id").cloned() {
        // `report_layout = self.env['report.layout'].browse(vals['report_layout_id'])`
        let report_layout = recs.model("report.layout").browse(ids_of_value(&report_layout_id));
        // `company_vals['external_report_layout_id'] = report_layout.view_id.id if report_layout else False`
        let view_id = if report_layout.is_empty() {
            Value::Bool(false)
        } else {
            m2o_id_value(&report_layout.recs("view_id").await?)
        };
        company_vals.insert("external_report_layout_id".to_string(), view_id);
    }

    Ok(company_vals)
}

method! {
    /// `_onchange_company_id(self)` (base_document_layout.py:180),
    /// `@api.onchange('company_id')`.
    pub async fn _onchange_company_id(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let account_wizards = recs
            .filtered(|wizard| {
                Box::pin(async move {
                    let is_configurator = ret_value(
                        wizard.call("_is_account_layout_configurator", &[], &Object::new()).await?,
                        "_is_account_layout_configurator",
                    )?;
                    Ok(is_configurator.is_truthy())
                })
            })
            .await?;

        // `super(BaseDocumentLayout, self - account_wizards)._onchange_company_id()`
        let non_account_wizards = recs.difference(&account_wizards)?;
        cx.call_super(&non_account_wizards, args, kwargs).await?;

        if !account_wizards.is_empty() {
            for wizard in account_wizards.iter() {
                let company = wizard.recs("company_id").await?;
                ret_value(wizard.call("_check_company_access", &[rec_ids_value(&company)?], &Object::new()).await?, "_check_company_access")?;
            }
            // Call super() as sudo since account users cannot read the ir.ui.view referenced by external_report_layout_id.
            cx.call_super(&account_wizards.sudo(true), args, kwargs).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_asset_style(self)` (base_document_layout.py:192).
    pub async fn _get_asset_style(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let is_configurator = ret_value(
            recs.call("_is_account_layout_configurator", &[], &Object::new()).await?,
            "_is_account_layout_configurator",
        )?
        .is_truthy();
        if !is_configurator {
            return cx.call_super(recs, args, kwargs).await;
        }
        // `self.env['ir.qweb'].sudo()._render('web.styles_company_report', {'company_ids': self.sudo()}, raise_if_not_found=False)`
        // — `company_ids` travels as ids (a `Records` cannot travel inside a
        // `Value`).
        Ok(Ret::Value(ret_value(
            recs.model("ir.qweb")
                .sudo(true)
                .call(
                    "_render",
                    &[v!("web.styles_company_report")],
                    &vals! {
                        "values": v!({"company_ids": rec_ids_value(&recs.sudo(true))?}),
                        "raise_if_not_found": false,
                    },
                )
                .await?,
            "ir.qweb._render",
        )?))
    }
}

method! {
    /// `create(self, vals_list)` (base_document_layout.py:201),
    /// `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Bool(false))?;
        p.done()?;
        let is_configurator = ret_value(
            recs.call("_is_account_layout_configurator", &[], &Object::new()).await?,
            "_is_account_layout_configurator",
        )?
        .is_truthy();
        if !is_configurator {
            return cx.call_super(recs, args, kwargs).await;
        }

        recs.check_access("create").await?;
        // `vals_list = [dict(vals) for vals in vals_list]` — the port works on
        // its own copies of the vals dicts (see `extract_company_layout_vals`).
        let mut vals_list: Vec<Object> = vals_list
            .as_slice()
            .unwrap_or(&[])
            .iter()
            .map(|vals| vals.as_object().cloned().unwrap_or_default())
            .collect();
        let mut companies: Vec<Records> = Vec::new();
        let mut company_vals_list: Vec<Object> = Vec::new();

        for vals in &mut vals_list {
            let company = recs
                .model("res.company")
                .browse(ids_of_value(&py_or(
                    vals.get("company_id").unwrap_or(&Value::Bool(false)),
                    &Value::from(recs.env().company().await?.id()?.as_i64().unwrap_or(0)),
                )));
            ret_value(recs.call("_check_company_access", &[rec_ids_value(&company)?], &Object::new()).await?, "_check_company_access")?;
            vals.insert("company_id".to_string(), m2o_id_value(&company));

            companies.push(company);
            // `_extract_company_layout_vals(vals)` pops the company fields from
            // the dict in place; the cleaned vals go to `super().create(...)`.
            let mut remaining = std::mem::take(vals);
            let company_vals = extract_company_layout_vals(recs, std::mem::take(&mut remaining)).await?;
            *vals = remaining;
            company_vals_list.push(company_vals);
        }

        // `super(BaseDocumentLayout, self.sudo()).create(vals_list).with_env(self.env)`
        let records = call_recs(
            cx.call_super(&recs.sudo(true), &[Value::from_vec(vals_list)], kwargs).await?,
            recs,
        )
        .with_env(recs.env().clone());

        for (company, company_vals) in companies.iter().zip(&company_vals_list) {
            if !company_vals.is_empty() {
                company.sudo(true).write(company_vals.clone()).await?;
            }
        }

        Ok(Ret::Records(records))
    }
}

method! {
    /// `write(self, vals)` (base_document_layout.py:228).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Value::object())?.as_object().cloned().unwrap_or_default();
        p.done()?;
        let is_configurator = ret_value(
            recs.call("_is_account_layout_configurator", &[], &Object::new()).await?,
            "_is_account_layout_configurator",
        )?
        .is_truthy();
        if !is_configurator {
            return cx.call_super(recs, args, kwargs).await;
        }

        let mut vals = vals;
        let companies = if let Some(company_id) = vals.get("company_id").cloned() {
            recs.model("res.company").browse(ids_of_value(&company_id))
        } else {
            recs.recs("company_id").await?
        };
        ret_value(recs.call("_check_company_access", &[rec_ids_value(&companies)?], &Object::new()).await?, "_check_company_access")?;

        let company_vals = extract_company_layout_vals(recs, std::mem::take(&mut vals)).await?;

        let res = cx.call_super(recs, &[Value::Object(vals)], kwargs).await?;

        if !company_vals.is_empty() {
            companies.sudo(true).write(company_vals).await?;
        }

        Ok(res)
    }
}

method! {
    /// `action_configure_later(self)` (base_document_layout.py:249).
    pub async fn action_configure_later(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let report_action = recs.env().context().get("report_action").cloned().unwrap_or(Value::Bool(false));
        if !report_action.is_truthy() {
            return Ok(Ret::Value(v!({"type": "ir.actions.act_window_close"})));
        }

        recs.check_access("write").await?;
        let company = recs.recs("company_id").await?;
        ret_value(recs.call("_check_company_access", &[rec_ids_value(&company)?], &Object::new()).await?, "_check_company_access")?;
        // `self.company_id.sudo().external_report_layout_id = False`
        company.sudo(true).set("external_report_layout_id", Value::Bool(false)).await?;
        Ok(Ret::Value(report_action))
    }
}

/// The classes of this unit file, for `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(BaseDocumentLayout)]
}
