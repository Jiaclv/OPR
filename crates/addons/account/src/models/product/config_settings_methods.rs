//! Port of the `ResConfigSettings` methods of
//! `odoo/addons/account/models/res_config_settings.py` lines 244-347 (unit
//! account-mdl-product): the chart-of-account install on save, the
//! digitization-module computes, the tax-exigibility onchange and the two
//! actions. The `ModelDef` description lives in the sibling
//! [`super::config_settings`] module.

use odoo::prelude::*;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::{call_bool, call_value, id_value, into_recs, rec_ids_value, value_eq, PEPPOL_LIST};

odoo_orm::method! {
    /// `_compute_is_account_peppol_eligible(self)` (res_config_settings.py:245):
    /// we want to show Peppol settings only to customers that are eligible
    /// for Peppol, except countries that are not in Europe.
    pub async fn compute_is_account_peppol_eligible(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for config in recs.iter() {
            let country_code = config.get("country_code").await?;
            let eligible = match country_code.as_str() {
                Some(code) => PEPPOL_LIST.contains(&code),
                // Python: `False in PEPPOL_LIST` is False
                None => false,
            };
            config.set("is_account_peppol_eligible", Value::from(eligible)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `set_values(self)` (res_config_settings.py:251): install a chart of
    /// accounts for the given company (if required) and enable the VIES
    /// module when the check is wanted.
    pub async fn set_values(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        cx.call_super(recs, args, kwargs).await?;
        // install a chart of accounts for the given company (if required)
        let env_company = recs.env().company().await?;
        let company = recs.recs("company_id").await?;
        let chart_template = recs.get("chart_template").await?;
        let company_chart_template = company.get("chart_template").await?;
        if env_company == company
            && chart_template.is_truthy()
            && !value_eq(&chart_template, &company_chart_template)
        {
            recs.model("account.chart.template")
                .call("try_loading", &[chart_template.clone()], &vals! {"company": rec_ids_value(&company)?})
                .await?;
            company.call("_initiate_account_onboardings", &[], &Object::new()).await?;
        }
        // Install `l10n_eu_account_vies` if the user wants to use the VAT
        // number validation with VIES.
        let module_l10n_eu_account_vies = recs.get("module_l10n_eu_account_vies").await?;
        let vat_check_vies = recs.get("vat_check_vies").await?;
        if !module_l10n_eu_account_vies.is_truthy() && vat_check_vies.is_truthy() {
            recs.set("module_l10n_eu_account_vies", Value::from(true)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `reload_template(self)` (res_config_settings.py:262): reload the chart
    /// template of the company.
    pub async fn reload_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let company = recs.recs("company_id").await?;
        let chart_template = company.get("chart_template").await?;
        recs.model("account.chart.template")
            .call("try_loading", &[chart_template], &vals! {"company": rec_ids_value(&company)?})
            .await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_has_chart_of_accounts(self)` (res_config_settings.py:266).
    pub async fn compute_has_chart_of_accounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let company = recs.recs("company_id").await?;
        let chart_template = company.get("chart_template").await?;
        recs.set("has_chart_of_accounts", Value::from(chart_template.is_truthy())).await?;
        // self.has_accounting_entries = self.company_id.root_id._existing_accounting()
        let root = company.mapped_recs("root_id").await?;
        let existing_accounting = call_bool(&root, "_existing_accounting", &[], &Object::new()).await?;
        recs.set("has_accounting_entries", Value::from(existing_accounting)).await?;
        Ok(Ret::None)
    }
}

/// The body shared by the three digitization computes
/// (res_config_settings.py:271, 276, 281): the setting follows the
/// `module_account_extract` flag only when the Odoo module is installed.
async fn compute_module_extract(recs: &Records, config_field: &str, module_name: &str) -> OdooResult<()> {
    for config in recs.iter() {
        let module_account_extract = config.get("module_account_extract").await?;
        let mut installed = false;
        if module_account_extract.is_truthy() {
            // config.module_account_extract and
            //     self.env['ir.module.module']._get(<module>).state == 'installed'
            let module_model = recs.model("ir.module.module");
            let module = into_recs(
                module_model.call("_get", &[Value::from(module_name)], &Object::new()).await?,
                &module_model,
            )?;
            let state = module.get("state").await?;
            installed = value_eq(&state, &v!("installed"));
        }
        config.set(config_field, Value::from(installed)).await?;
    }
    Ok(())
}

odoo_orm::method! {
    /// `_compute_module_account_invoice_extract(self)`
    /// (res_config_settings.py:271).
    pub async fn compute_module_account_invoice_extract(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        compute_module_extract(recs, "module_account_invoice_extract", "account_invoice_extract").await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_module_account_bank_statement_extract(self)`
    /// (res_config_settings.py:276).
    pub async fn compute_module_account_bank_statement_extract(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        compute_module_extract(recs, "module_account_bank_statement_extract", "account_bank_statement_extract")
            .await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_module_account_loan_extract(self)`
    /// (res_config_settings.py:281).
    pub async fn compute_module_account_loan_extract(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        compute_module_extract(recs, "module_account_loan_extract", "account_loans_extract").await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `onchange_analytic_accounting(self)` (res_config_settings.py:286):
    /// accounting goes with the analytic accounting group.
    pub async fn onchange_analytic_accounting(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if recs.get("group_analytic_accounting").await?.is_truthy() {
            recs.set("module_account_accountant", Value::from(true)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `onchange_module_account_budget(self)` (res_config_settings.py:291):
    /// budgets need the analytic accounting group.
    pub async fn onchange_module_account_budget(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if recs.get("module_account_budget").await?.is_truthy() {
            recs.set("group_analytic_accounting", Value::from(true)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_onchange_tax_exigibility(self)` (res_config_settings.py:296):
    /// cash-basis taxes cannot be turned off from the settings.
    pub async fn onchange_tax_exigibility(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let company = recs.env().company().await?;
        let tax_model = recs.model("account.tax");
        let check_company_domain =
            call_value(&tax_model, "_check_company_domain", &[rec_ids_value(&company)?], &Object::new()).await?;
        let mut leaves = check_company_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        leaves.push(v!(["tax_exigibility", "=", "on_payment"]));
        let tax = tax_model.search(&Value::from_vec(leaves), 0, Some(1), None).await?;
        let mut res = Object::new();
        if !recs.get("tax_exigibility").await?.is_truthy() && !tax.is_empty() {
            recs.set("tax_exigibility", Value::from(true)).await?;
            res.insert(
                "warning".to_string(),
                Value::Object(vals! {
                    "title": "Error!",
                    "message": "You cannot disable this setting because some of your taxes are cash basis. Modify your taxes first before disabling this setting.",
                }),
            );
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

odoo_orm::method! {
    /// `_compute_terms_preview(self)` (res_config_settings.py:312): we
    /// display the preview button only if the terms_type is html in the
    /// setting but also on the company, to avoid landing on an error page
    /// (see terms.py controller).
    pub async fn compute_terms_preview(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let env_terms_type = recs.env().company().await?.get("terms_type").await?;
        for setting in recs.iter() {
            let terms_type = setting.get("terms_type").await?;
            let preview_ready = value_eq(&env_terms_type, &v!("html")) && value_eq(&terms_type, &v!("html"));
            setting.set("preview_ready", Value::from(preview_ready)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `action_update_terms(self)` (res_config_settings.py:318).
    pub async fn action_update_terms(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        if recs.contains_field("website_id")
            && call_bool(
                &recs.env().user(),
                "has_group",
                &[v!("website.group_website_designer")],
                &Object::new(),
            )
            .await?
        {
            // return self.env["website"].get_client_action('/terms', True)
            let action = call_value(
                &recs.model("website"),
                "get_client_action",
                &[v!("/terms"), v!(true)],
                &Object::new(),
            )
            .await?;
            return Ok(Ret::Value(action));
        }
        let view = recs.env().ref_("account.res_company_view_form_terms", false).await?;
        let view_id = match view {
            Some(view) => id_value(&view)?,
            None => Value::Bool(false),
        };
        let action = vals! {
            "name": "Update Terms & Conditions",
            "type": "ir.actions.act_window",
            "view_mode": "form",
            "res_model": "res.company",
            "view_id": view_id,
            "target": "new",
            "res_id": id_value(&recs.recs("company_id").await?)?,
        };
        Ok(Ret::Value(Value::Object(action)))
    }
}

odoo_orm::method! {
    /// `action_eu_oss_tax_mapping(self)` (res_config_settings.py:332):
    /// install `l10n_eu_oss` if needed, map the taxes of the allowed
    /// companies and notify.
    pub async fn action_eu_oss_tax_mapping(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let l10n_eu_oss_module = recs
            .model("ir.module.module")
            .search(&v!([v!(["name", "=", "l10n_eu_oss"])]), 0, Some(1), None)
            .await?;
        if !l10n_eu_oss_module.is_empty() {
            let state = l10n_eu_oss_module.get("state").await?;
            if !value_eq(&state, &v!("installed")) {
                l10n_eu_oss_module.call("button_immediate_install", &[], &Object::new()).await?;
            }
            let companies = recs.env().companies().await?;
            companies.call("_map_eu_taxes", &[], &Object::new()).await?;
            let params = vals! {
                "type": "success",
                "message": "EU OSS tax mapping has been successfully activated and updated.",
                // Reload the settings as when the button returns nothing, else
                // the next save fails on required fields.
                "next": v!({"type": "ir.actions.act_window_close"}),
            };
            let action = vals! {
                "type": "ir.actions.client",
                "tag": "display_notification",
                "params": Value::Object(params),
            };
            return Ok(Ret::Value(Value::Object(action)));
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use odoo_orm::addon::ModelDef;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::Id;
    use odoo_orm::method::Method;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    use super::super::config_settings::ResConfigSettings;

    /// A fixture `res.config.settings` with the `country_code` char field, on
    /// a null-cursor environment: enough for the Peppol eligibility compute.
    fn fixture_env() -> Environment {
        let mut class = ModelClass::new("res.config.settings", ModelMeta::new("res.config.settings"));
        let mut country_code = FieldDef::char("country_code");
        country_code.setup_attrs("res.config.settings", "country_code");
        class.fields.insert("country_code".to_string(), country_code);
        let mut eligible = FieldDef::boolean("is_account_peppol_eligible");
        eligible.setup_attrs("res.config.settings", "is_account_peppol_eligible");
        class.fields.insert("is_account_peppol_eligible".to_string(), eligible);
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in ResConfigSettings.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
        let mut registry = Registry::init("test_db", Vec::new());
        let class = Arc::new(class);
        registry.set_model("res.config.settings", Arc::clone(&class));
        Environment::null_cursor(Arc::new(registry))
    }

    async fn settings_with_country_code(code: Value) -> Records {
        let env = fixture_env();
        let class = env.registry().get_model("res.config.settings").unwrap();
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        recs.new_record(vals! {"country_code": code}, None, None).await.unwrap()
    }

    #[tokio::test]
    async fn test_compute_is_account_peppol_eligible() {
        // the countries of PEPPOL_LIST are eligible, the others are not
        for (code, eligible) in [
            ("DE", true),
            ("AT", true),
            ("GB", true),
            ("RO", true),
            ("US", false),
            ("CN", false),
        ] {
            let settings = settings_with_country_code(Value::from(code)).await;
            settings.call("_compute_is_account_peppol_eligible", &[], &Object::new()).await.unwrap();
            let value = settings.get("is_account_peppol_eligible").await.unwrap();
            assert_eq!(value, Value::Bool(eligible), "{code}");
        }
        // no country: False (`False in PEPPOL_LIST` is False in Python)
        let settings = settings_with_country_code(Value::Bool(false)).await;
        settings.call("_compute_is_account_peppol_eligible", &[], &Object::new()).await.unwrap();
        let value = settings.get("is_account_peppol_eligible").await.unwrap();
        assert_eq!(value, Value::Bool(false));
    }
}
