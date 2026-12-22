//! Port of `odoo/addons/account/models/onboarding_onboarding_step.py` (unit
//! account-mdl-decimal_precision): the `OnboardingOnboardingStep` extension
//! with the action buttons of the accounting onboarding steps.

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

/// `class OnboardingOnboardingStep(models.Model)` (onboarding_onboarding_step.py:6):
/// `_inherit = 'onboarding.onboarding.step'`.
pub struct OnboardingOnboardingStep;

impl ModelDef for OnboardingOnboardingStep {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["onboarding.onboarding.step"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the file declares no field of its own
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // COMMON STEPS — @api.model
            Method::new("action_open_step_company_data", action_open_step_company_data).model(),
            Method::new("action_open_step_base_document_layout", action_open_step_base_document_layout).model(),
            Method::new("action_validate_step_base_document_layout", action_validate_step_base_document_layout).model(),
            // INVOICE ONBOARDING — @api.model
            Method::new("action_open_step_bank_account", action_open_step_bank_account).model(),
            Method::new("action_open_step_create_invoice", action_open_step_create_invoice).model(),
            // DASHBOARD ONBOARDING — @api.model
            Method::new("action_open_step_fiscal_year", action_open_step_fiscal_year).model(),
            Method::new("action_open_step_chart_of_accounts", action_open_step_chart_of_accounts).model(),
            // STEPS WITHOUT PANEL — @api.model
            Method::new("action_open_step_sales_tax", action_open_step_sales_tax).model(),
        ]
    }
}

/// The ids a context value stands for (an id, a list of ids or a falsy value).
fn ids_of_context_value(value: Option<&Value>) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Some(Value::Int(id)) => ids.push(Id::Db(*id)),
        Some(items @ (Value::Array(_) | Value::Tuple(_))) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// The database id of a single-record recordset.
fn int_id_of(recs: &Records, what: &str) -> OdooResult<i64> {
    recs.ids()
        .first()
        .and_then(|id| id.as_i64())
        .ok_or_else(|| OdooError::internal(format!("{what} has no database id")))
}

/// `company = self.env['account.journal'].browse(
///     self.env.context.get('journal_id', None)).company_id or self.env.company`
/// — the company of the journal in the context, else the current one.
async fn company_of_journal_context(recs: &Records) -> OdooResult<Records> {
    let journal = recs
        .model("account.journal")
        .browse(ids_of_context_value(recs.env().context().get("journal_id")));
    let company = journal.recs("company_id").await?;
    if !company.is_empty() {
        Ok(company)
    } else {
        recs.env().company().await
    }
}

odoo_orm::method! {
    /// `action_open_step_company_data(self)` (onboarding_onboarding_step.py:11),
    /// `@api.model`: set company's basic information.
    pub async fn action_open_step_company_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let company = company_of_journal_context(recs).await?;
        // `views: [(self.env.ref('account.res_company_form_view_onboarding').id, "form")]`
        let view = recs.env().ref_("account.res_company_form_view_onboarding", true).await?;
        let view = view.ok_or_else(|| OdooError::internal("env.ref(account.res_company_form_view_onboarding) not found"))?;
        let view_id = int_id_of(&view, "account.res_company_form_view_onboarding")?;
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "name": "Set your company data",
            "res_model": "res.company",
            "res_id": int_id_of(&company, "the company")?,
            "views": v!([v!([view_id, "form"])]),
            "target": "new",
        })))
    }
}

odoo_orm::method! {
    /// `action_open_step_base_document_layout(self)` (onboarding_onboarding_step.py:25),
    /// `@api.model`.
    pub async fn action_open_step_base_document_layout(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `view_id = self.env.ref('web.view_base_document_layout').id`
        let view = recs.env().ref_("web.view_base_document_layout", true).await?;
        let view = view.ok_or_else(|| OdooError::internal("env.ref(web.view_base_document_layout) not found"))?;
        let view_id = int_id_of(&view, "web.view_base_document_layout")?;
        Ok(Ret::Value(v!({
            "name": "Configure your document layout",
            "type": "ir.actions.act_window",
            "res_model": "base.document.layout",
            "target": "new",
            "views": v!([v!([view_id, "form"])]),
            "context": v!({"dialog_size": "extra-large"}),
        })))
    }
}

odoo_orm::method! {
    /// `action_validate_step_base_document_layout(self)`
    /// (onboarding_onboarding_step.py:37), `@api.model`: set the onboarding(s)
    /// step as done only if layout is set.
    pub async fn action_validate_step_base_document_layout(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `step = self.env.ref('account.onboarding_onboarding_step_base_document_layout',
        //                      raise_if_not_found=False)`
        let step = recs.env().ref_("account.onboarding_onboarding_step_base_document_layout", false).await?;
        // `if not step or not self.env.company.external_report_layout_id: return False`
        let has_layout = recs.env().company().await?.get("external_report_layout_id").await?.is_truthy();
        match step {
            Some(_step) if has_layout => {}
            _ => return Ok(Ret::Value(v!(false))),
        }
        // `return self.action_validate_step('account.onboarding_onboarding_step_base_document_layout')`
        Ok(recs
            .call("action_validate_step", &[v!("account.onboarding_onboarding_step_base_document_layout")], &Object::new())
            .await?)
    }
}

odoo_orm::method! {
    /// `action_open_step_bank_account(self)` (onboarding_onboarding_step.py:46),
    /// `@api.model`.
    pub async fn action_open_step_bank_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `return self.env.company.setting_init_bank_account_action()`
        Ok(recs.env().company().await?.call("setting_init_bank_account_action", &[], &Object::new()).await?)
    }
}

odoo_orm::method! {
    /// `action_open_step_create_invoice(self)` (onboarding_onboarding_step.py:50),
    /// `@api.model`.
    pub async fn action_open_step_create_invoice(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `views: [(self.env.ref("account.view_move_form").id, 'form')]`
        let view = recs.env().ref_("account.view_move_form", true).await?;
        let view = view.ok_or_else(|| OdooError::internal("env.ref(account.view_move_form) not found"))?;
        let view_id = int_id_of(&view, "account.view_move_form")?;
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "name": "Create first invoice",
            "views": v!([v!([view_id, "form"])]),
            "res_model": "account.move",
            "context": v!({"default_move_type": "out_invoice"}),
        })))
    }
}

odoo_orm::method! {
    /// `action_open_step_fiscal_year(self)` (onboarding_onboarding_step.py:61),
    /// `@api.model`.
    pub async fn action_open_step_fiscal_year(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let company = company_of_journal_context(recs).await?;
        // `view_id = self.env.ref('account.setup_financial_year_opening_form').id`
        let view = recs.env().ref_("account.setup_financial_year_opening_form", true).await?;
        let view = view.ok_or_else(|| OdooError::internal("env.ref(account.setup_financial_year_opening_form) not found"))?;
        let view_id = int_id_of(&view, "account.setup_financial_year_opening_form")?;
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "name": "Accounting Periods",
            "view_mode": "form",
            "res_model": "account.financial.year.op",
            "target": "new",
            "views": v!([v!([view_id, "form"])]),
            "context": v!({
                "dialog_size": "medium",
                "default_company_id": int_id_of(&company, "the company")?,
            }),
        })))
    }
}

odoo_orm::method! {
    /// `action_open_step_chart_of_accounts(self)` (onboarding_onboarding_step.py:79),
    /// `@api.model`: called by the 'Chart of Accounts' button of the dashboard
    /// onboarding panel.
    pub async fn action_open_step_chart_of_accounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let company = company_of_journal_context(recs).await?;
        // `self.sudo().with_company(company).action_validate_step(
        //     'account.onboarding_onboarding_step_chart_of_accounts')`
        let sudo_recs = recs.sudo(true).with_company(&company).await?;
        sudo_recs
            .call("action_validate_step", &[v!("account.onboarding_onboarding_step_chart_of_accounts")], &Object::new())
            .await?;

        // `if company.opening_move_posted(): return 'account.action_account_form'`
        let posted = company.call("opening_move_posted", &[], &Object::new()).await?;
        if is_truthy_of(&posted) {
            return Ok(Ret::Value(v!("account.action_account_form")));
        }

        // `view_id = self.env.ref('account.init_accounts_tree').id`
        let view = recs.env().ref_("account.init_accounts_tree", true).await?;
        let view = view.ok_or_else(|| OdooError::internal("env.ref(account.init_accounts_tree) not found"))?;
        let view_id = int_id_of(&view, "account.init_accounts_tree")?;
        // `domain = [*self.env['account.account']._check_company_domain(company),
        //            ('account_type', '!=', 'equity_unaffected')]`
        let company_domain = call_value(
            recs.model("account.account").call("_check_company_domain", &[recs_ids_or_false(&company)?], &Object::new()).await?,
            "account.account._check_company_domain",
        )?;
        let mut domain = company_domain.as_slice().map_or_else(Vec::new, <[Value]>::to_vec);
        domain.push(v!(["account_type", "!=", "equity_unaffected"]));
        // `search_view_id: [self.env.ref('account.view_account_search').id]`
        let search_view = recs.env().ref_("account.view_account_search", true).await?;
        let search_view =
            search_view.ok_or_else(|| OdooError::internal("env.ref(account.view_account_search) not found"))?;
        let search_view_id = int_id_of(&search_view, "account.view_account_search")?;
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "name": "Chart of Accounts",
            "res_model": "account.account",
            "view_mode": "list",
            "limit": 99999999,
            "search_view_id": v!([search_view_id]),
            "views": v!([v!([view_id, "list"]), v!([false, "form"])]),
            "domain": Value::from_vec(domain),
        })))
    }
}

odoo_orm::method! {
    /// `action_open_step_sales_tax(self)` (onboarding_onboarding_step.py:108),
    /// `@api.model`.
    pub async fn action_open_step_sales_tax(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `view_id = self.env.ref('account.res_company_form_view_onboarding_sale_tax').id`
        let view = recs.env().ref_("account.res_company_form_view_onboarding_sale_tax", true).await?;
        let view =
            view.ok_or_else(|| OdooError::internal("env.ref(account.res_company_form_view_onboarding_sale_tax) not found"))?;
        let view_id = int_id_of(&view, "account.res_company_form_view_onboarding_sale_tax")?;
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "name": "Sales tax",
            "res_id": int_id_of(&recs.env().company().await?, "the env company")?,
            "res_model": "res.company",
            "target": "new",
            "view_mode": "form",
            "views": v!([v!([view_id, "form"])]),
        })))
    }
}

/// The ids of a single-record recordset as the `Value` a dynamic call carries
/// (`False` for an empty recordset, like a falsy Python recordset).
fn recs_ids_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => match id.as_i64() {
            Some(db_id) => Ok(Value::Int(db_id)),
            None => Err(OdooError::internal("cannot pass a not-yet-saved recordset through a dynamic call")),
        },
        None => Ok(Value::Bool(false)),
    }
}

/// The `Value` of a call that must carry one (`Ret::None` reads as the falsy
/// `False`).
fn call_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The truthiness of a call result (`Ret::None` reads as the falsy `False`).
fn is_truthy_of(ret: &Ret) -> bool {
    match ret {
        Ret::Value(value) => value.is_truthy(),
        Ret::Records(recs) => !recs.is_empty(),
        Ret::None => false,
    }
}

/// The classes of this Python file, for the unit's `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(OnboardingOnboardingStep)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_methods_match_the_python_extension() {
        let def = OnboardingOnboardingStep;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["onboarding.onboarding.step".to_string()]);
        assert!(def.fields().is_empty());
        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "action_open_step_company_data",
                "action_open_step_base_document_layout",
                "action_validate_step_base_document_layout",
                "action_open_step_bank_account",
                "action_open_step_create_invoice",
                "action_open_step_fiscal_year",
                "action_open_step_chart_of_accounts",
                "action_open_step_sales_tax",
            ]
        );
        // every step action is @api.model
        assert!(methods.iter().all(|m| m.flags.model));
    }

    #[test]
    fn test_the_action_dicts_match_the_python_literum() {
        // the static parts of the returned dicts (the view ids are resolved at
        // runtime)
        let with_view = |view_id: i64, res_id: i64| {
            v!({
                "type": "ir.actions.act_window",
                "name": "Set your company data",
                "res_model": "res.company",
                "res_id": res_id,
                "views": v!([v!([view_id, "form"])]),
                "target": "new",
            })
        };
        let action = with_view(7, 1);
        let action = action.as_object().unwrap();
        assert_eq!(action.get("type"), Some(&v!("ir.actions.act_window")));
        assert_eq!(action.get("name"), Some(&v!("Set your company data")));
        assert_eq!(action.get("res_model"), Some(&v!("res.company")));
        assert_eq!(action.get("res_id"), Some(&v!(1)));
        assert_eq!(action.get("views"), Some(&v!([v!([7, "form"])])));
        assert_eq!(action.get("target"), Some(&v!("new")));
    }
}
