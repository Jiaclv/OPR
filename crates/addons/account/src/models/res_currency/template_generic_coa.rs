//! Port of `odoo/addons/account/models/template_generic_coa.py` (unit
//! account-mdl-res_currency): the `AccountChartTemplate` extension providing
//! the `generic_coa` chart template data.
//!
//! The three methods carry the `@template('generic_coa'[, model])` decorator
//! (`_l10n_template = (template, model, demo)`); the decorator machinery and
//! its process-wide registration table belong to unit
//! account-mdl-chart_template_2 (`chart_template_2/template_register.rs`) —
//! the bodies below are written in the `TemplateFunc` shape so the integrator
//! can register them there (see "For the integrator" in the status file).

use std::future::Future;
use std::pin::Pin;

use odoo::prelude::*;

use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

/// The boxed future of a template function (`func(self, template_code)`
/// returning the data dict or `None`), as `chart_template_2` defines it.
#[allow(dead_code)]
type BoxedTemplateFuture<'a> =
    Pin<Box<dyn Future<Output = OdooResult<Option<Object>>> + Send + 'a>>;

/// `class AccountChartTemplate(models.AbstractModel)` (template_generic_coa.py:5):
/// `_inherit = "account.chart.template"`.
pub struct AccountChartTemplate;

impl ModelDef for AccountChartTemplate {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["account.chart.template"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the file declares no field of its own
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @template('generic_coa')
            Method::new("_get_generic_coa_template_data", _get_generic_coa_template_data),
            // @template('generic_coa', 'res.company')
            Method::new("_get_generic_coa_res_company", _get_generic_coa_res_company),
            // @template('generic_coa', 'account.account')
            Method::new("_get_generic_coa_account_account", _get_generic_coa_account_account),
        ]
    }
}

/// The body of `_get_generic_coa_template_data` (template_generic_coa.py:9):
/// the data necessary for the chart template — all the values that are not
/// stored but are used to instantiate the chart of accounts (common keys:
/// `name`, `country`, `code_digits`).
async fn get_generic_coa_template_data_body(_recs: &Records, _template_code: &str) -> OdooResult<Option<Object>> {
    let mut data = Object::new();
    // `_('Generic (Minimal) Chart of Accounts')` — the English source
    data.insert("name".to_string(), v!("Generic (Minimal) Chart of Accounts"));
    data.insert("country".to_string(), Value::Null);
    Ok(Some(data))
}

#[allow(dead_code)]
fn get_generic_coa_template_data_func<'a>(recs: &'a Records, template_code: &'a str) -> BoxedTemplateFuture<'a> {
    Box::pin(async move { get_generic_coa_template_data_body(recs, template_code).await })
}

/// The body of `_get_generic_coa_res_company` (template_generic_coa.py:25):
/// the data to be written on the company, a mapping of the XMLID to the
/// create/write values of a record (`dict[(str, int), dict]` — the port keys
/// the single record by the company id as a string, the only key type an
/// `Object` carries).
async fn get_generic_coa_res_company_body(recs: &Records, _template_code: &str) -> OdooResult<Option<Object>> {
    let company_id = recs.env().company().await?.int_ids()?.first().copied().unwrap_or_default();
    let mut values = Object::new();
    for (key, value) in [
        ("anglo_saxon_accounting", v!(true)),
        ("account_fiscal_country_id", v!("base.us")),
        ("bank_account_code_prefix", v!("1014")),
        ("cash_account_code_prefix", v!("1015")),
        ("transfer_account_code_prefix", v!("1017")),
        ("account_default_pos_receivable_account_id", v!("pos_receivable")),
        ("income_currency_exchange_account_id", v!("income_currency_exchange")),
        ("expense_currency_exchange_account_id", v!("expense_currency_exchange")),
        ("default_cash_difference_income_account_id", v!("cash_diff_income")),
        ("default_cash_difference_expense_account_id", v!("cash_diff_expense")),
        ("account_journal_early_pay_discount_loss_account_id", v!("cash_discount_loss")),
        ("account_journal_early_pay_discount_gain_account_id", v!("cash_discount_gain")),
        ("expense_account_id", v!("expense")),
        ("income_account_id", v!("income")),
        ("receivable_account_id", v!("receivable")),
        ("payable_account_id", v!("payable")),
        ("deferred_expense_account_id", v!("prepayments")),
        ("account_stock_valuation_id", v!("stock_valuation")),
        ("account_production_wip_account_id", v!("wip")),
        ("account_production_wip_overhead_account_id", v!("cost_of_production")),
        ("account_bills_to_receive_id", v!("accrued_expenses")),
        ("account_billed_not_received_id", v!("prepayments")),
        ("account_invoices_to_issue_id", v!("accrued_income")),
        ("account_invoiced_not_delivered_id", v!("deferred_revenue")),
    ] {
        values.insert(key.to_string(), value);
    }
    let mut data = Object::new();
    data.insert(company_id.to_string(), Value::Object(values));
    Ok(Some(data))
}

#[allow(dead_code)]
fn get_generic_coa_res_company_func<'a>(recs: &'a Records, template_code: &'a str) -> BoxedTemplateFuture<'a> {
    Box::pin(async move { get_generic_coa_res_company_body(recs, template_code).await })
}

/// The body of `_get_generic_coa_account_account` (template_generic_coa.py:62).
async fn get_generic_coa_account_account_body(_recs: &Records, _template_code: &str) -> OdooResult<Option<Object>> {
    let mut stock_valuation = Object::new();
    stock_valuation.insert("account_stock_variation_id".to_string(), v!("stock_variation"));
    let mut data = Object::new();
    data.insert("stock_valuation".to_string(), Value::Object(stock_valuation));
    Ok(Some(data))
}

#[allow(dead_code)]
fn get_generic_coa_account_account_func<'a>(recs: &'a Records, template_code: &'a str) -> BoxedTemplateFuture<'a> {
    Box::pin(async move { get_generic_coa_account_account_body(recs, template_code).await })
}

// The three methods as model methods (the Python wrappers are callable on the
// model too; the `@template` decorator strips the template-code argument when
// the template is fixed).
method! {
    /// `_get_generic_coa_template_data(self)` (template_generic_coa.py:9),
    /// `@template('generic_coa')`.
    pub async fn _get_generic_coa_template_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let data = get_generic_coa_template_data_body(recs, "").await?.unwrap_or_default();
        Ok(Ret::Value(Value::Object(data)))
    }
}

method! {
    /// `_get_generic_coa_res_company(self)` (template_generic_coa.py:25),
    /// `@template('generic_coa', 'res.company')`.
    pub async fn _get_generic_coa_res_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let data = get_generic_coa_res_company_body(recs, "").await?.unwrap_or_default();
        Ok(Ret::Value(Value::Object(data)))
    }
}

method! {
    /// `_get_generic_coa_account_account(self)` (template_generic_coa.py:62),
    /// `@template('generic_coa', 'account.account')`.
    pub async fn _get_generic_coa_account_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let data = get_generic_coa_account_account_body(recs, "").await?.unwrap_or_default();
        Ok(Ret::Value(Value::Object(data)))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    #[test]
    fn test_meta_and_registration_match_the_python_extension() {
        let def = AccountChartTemplate;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["account.chart.template".to_string()]);
        assert!(def.fields().is_empty());
        let names: Vec<&str> = def.methods().iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_get_generic_coa_template_data",
                "_get_generic_coa_res_company",
                "_get_generic_coa_account_account",
            ]
        );
    }

    #[tokio::test]
    async fn test_template_data_is_the_python_dict() {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("account.chart.template", ModelMeta::new("account.chart.template"));
        class.fields.insert("id".into(), FieldDef::id());
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in AccountChartTemplate.methods() {
            chains.entry(method.name.to_string()).or_default().insert(0, method);
        }
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
        registry.set_model("account.chart.template", Arc::new(class));
        let env = Environment::detached(Arc::new(registry));
        let class = env.registry().models.get("account.chart.template").unwrap().clone();
        let recs = Records::new(env, class, ());

        let data = get_generic_coa_template_data_body(&recs, "generic_coa").await.unwrap().unwrap();
        assert_eq!(data.get("name"), Some(&v!("Generic (Minimal) Chart of Accounts")));
        assert_eq!(data.get("country"), Some(&Value::Null));

        let accounts = get_generic_coa_account_account_body(&recs, "generic_coa").await.unwrap().unwrap();
        let stock_valuation = accounts.get("stock_valuation").and_then(Value::as_object).unwrap();
        assert_eq!(stock_valuation.get("account_stock_variation_id"), Some(&v!("stock_variation")));
    }
}
