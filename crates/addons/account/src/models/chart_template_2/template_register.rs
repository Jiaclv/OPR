//! Port of the `@template` decorator machinery and the root template
//! functions of `odoo/addons/account/models/chart_template.py`
//! (unit account-mdl-chart_template_2): the `_template_register` property
//! (lines 95-115), `_post_model_setup__` (117-119) and the seven functions
//! decorated with `@template` (1162-1266).
//!
//! The Python property walks the MRO of the registry class and collects every
//! function carrying the `_l10n_template` marker into
//! `{demo: {template: {model: [funcs]}}}`; the port keeps the same mapping in
//! a process-wide table the l10n modules register into (a function object
//! cannot be discovered by introspection in Rust — see the status file).

use std::sync::{LazyLock, Mutex, OnceLock};

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::csv_data::{deref_account_tags_body, parse_csv_body};

/// The boxed future a template function resolves to: `func(self,
/// template_code)` returns the data dict, or `None` (the Python functions
/// return a dict or `None`).
pub type BoxedTemplateFuture<'a> =
    Pin<Box<dyn Future<Output = OdooResult<Option<Object>>> + Send + 'a>>;

/// The shape of a `@template`-decorated function (`func(self, template_code)`).
pub type TemplateFn = for<'a> fn(&'a Records, &'a str) -> BoxedTemplateFuture<'a>;

/// One `@template`-decorated function: the data the decorator carries
/// (`wrapper._module`, `wrapper._l10n_template = (template, model, demo)`)
/// plus the function itself.
#[derive(Clone)]
pub struct TemplateFunc {
    /// The module the function originates from, used for code translations.
    pub module: &'static str,
    /// The `template` argument of the decorator: `None` when the function
    /// handles every template code itself.
    pub template: Option<&'static str>,
    /// The `model` argument of the decorator.
    pub model: &'static str,
    /// The `demo` argument of the decorator.
    pub demo: bool,
    /// The function.
    pub func: TemplateFn,
}

impl TemplateFunc {
    /// `func(self, template_code)`: run the function.
    pub async fn call(&self, recs: &Records, template_code: &str) -> OdooResult<Option<Object>> {
        (self.func)(recs, template_code).await
    }

    /// Whether the function is one of the `_template_register[demo][code]`
    /// bucket (the decorator's `demo` and `template` arguments).
    pub fn matches(&self, demo: bool, code: Option<&str>) -> bool {
        self.demo == demo && self.template.as_deref() == code
    }
}

/// The functions of one `_template_register[demo][code][model]` bucket.
pub fn functions_for<'a>(
    register: &'a [TemplateFunc],
    demo: bool,
    code: Option<&'a str>,
    model: &'a str,
) -> Vec<&'a TemplateFunc> {
    register.iter().filter(|func| func.matches(demo, code) && func.model == model).collect()
}

static TEMPLATE_REGISTER: LazyLock<Mutex<Vec<TemplateFunc>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// Register one `@template` function. The l10n modules call this from their
/// own chart template units, where the Python source decorates their
/// functions.
pub fn register_template_func(func: TemplateFunc) {
    TEMPLATE_REGISTER.lock().expect("template register").push(func);
}

/// The `_template_register` property (chart_template.py:95): the registered
/// template functions, the root functions of `account` included. The Python
/// property caches its result on the registry class (`cls._template_register
/// = template_register`); the port rebuilds the list from the registration
/// table (an O(n) copy of small `TemplateFunc` values).
pub fn template_register() -> Vec<TemplateFunc> {
    ensure_root_templates_registered();
    TEMPLATE_REGISTER.lock().expect("template register").clone()
}

static ROOT_TEMPLATES: OnceLock<()> = OnceLock::new();

/// Register the seven root `@template` functions of `account` once, on the
/// first `_template_register` access (the Python property computes them from
/// the class MRO lazily too).
fn ensure_root_templates_registered() {
    ROOT_TEMPLATES.get_or_init(|| {
        for func in [
            TemplateFunc {
                module: "account",
                template: None,
                model: "account.account",
                demo: false,
                func: get_account_account_func,
            },
            TemplateFunc {
                module: "account",
                template: None,
                model: "account.tax.group",
                demo: false,
                func: get_account_tax_group_func,
            },
            TemplateFunc {
                module: "account",
                template: None,
                model: "account.tax",
                demo: false,
                func: get_account_tax_func,
            },
            TemplateFunc {
                module: "account",
                template: None,
                model: "account.fiscal.position",
                demo: false,
                func: get_account_fiscal_position_func,
            },
            TemplateFunc {
                module: "account",
                template: None,
                model: "account.journal",
                demo: false,
                func: get_account_journal_func,
            },
            TemplateFunc {
                module: "account",
                template: None,
                model: "res.company",
                demo: false,
                func: get_account_res_company_func,
            },
            TemplateFunc {
                module: "account",
                template: None,
                model: "account.reconcile.model",
                demo: false,
                func: get_account_reconcile_model_func,
            },
        ] {
            register_template_func(func);
        }
    });
}

// ---------------------------------------------------------------------------
// `_post_model_setup__` (chart_template.py:117).
// ---------------------------------------------------------------------------

method! {
    /// `_post_model_setup__(self)` (chart_template.py:117): the Python method
    /// caches the `_template_register` property on the registry class. The
    /// port keeps the template functions in the process-wide registration
    /// table, which is already shared by every registry — nothing to do.
    pub async fn _post_model_setup__(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// The root template functions (chart_template.py:1162-1266). Each one has a
// body (called by the template registry as `func(self, template_code)`) and a
// method wrapper (the Python methods are callable on the model too).
// ---------------------------------------------------------------------------

/// The body of `_get_account_account` (chart_template.py:1163):
/// `@template(model='account.account')`.
async fn get_account_account_body(recs: &Records, template_code: &str) -> OdooResult<Object> {
    parse_csv_body(recs, template_code, "account.account", None).await
}

fn get_account_account_func<'a>(recs: &'a Records, template_code: &'a str) -> BoxedTemplateFuture<'a> {
    Box::pin(async move { get_account_account_body(recs, template_code).await.map(Some) })
}

method! {
    /// `_get_account_account(self, template_code)` (chart_template.py:1163),
    /// `@template(model='account.account')`.
    pub async fn _get_account_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_code: String = p.get("template_code", String::new())?;
        p.done()?;
        let data = get_account_account_body(recs, &template_code).await?;
        Ok(Ret::Value(Value::Object(data)))
    }
}

/// The body of `_get_account_tax_group` (chart_template.py:1167):
/// `@template(model='account.tax.group')`.
async fn get_account_tax_group_body(recs: &Records, template_code: &str) -> OdooResult<Object> {
    parse_csv_body(recs, template_code, "account.tax.group", None).await
}

fn get_account_tax_group_func<'a>(recs: &'a Records, template_code: &'a str) -> BoxedTemplateFuture<'a> {
    Box::pin(async move { get_account_tax_group_body(recs, template_code).await.map(Some) })
}

method! {
    /// `_get_account_tax_group(self, template_code)` (chart_template.py:1167),
    /// `@template(model='account.tax.group')`.
    pub async fn _get_account_tax_group(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_code: String = p.get("template_code", String::new())?;
        p.done()?;
        let data = get_account_tax_group_body(recs, &template_code).await?;
        Ok(Ret::Value(Value::Object(data)))
    }
}

/// The body of `_get_account_tax` (chart_template.py:1171):
/// `@template(model='account.tax')`.
async fn get_account_tax_body(recs: &Records, template_code: &str) -> OdooResult<Object> {
    let mut tax_data = parse_csv_body(recs, template_code, "account.tax", None).await?;
    deref_account_tags_body(recs, template_code, &mut tax_data).await?;
    Ok(tax_data)
}

fn get_account_tax_func<'a>(recs: &'a Records, template_code: &'a str) -> BoxedTemplateFuture<'a> {
    Box::pin(async move { get_account_tax_body(recs, template_code).await.map(Some) })
}

method! {
    /// `_get_account_tax(self, template_code)` (chart_template.py:1171),
    /// `@template(model='account.tax')`.
    pub async fn _get_account_tax(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_code: String = p.get("template_code", String::new())?;
        p.done()?;
        let data = get_account_tax_body(recs, &template_code).await?;
        Ok(Ret::Value(Value::Object(data)))
    }
}

/// The body of `_get_account_fiscal_position` (chart_template.py:1177):
/// `@template(model='account.fiscal.position')`.
async fn get_account_fiscal_position_body(recs: &Records, template_code: &str) -> OdooResult<Object> {
    parse_csv_body(recs, template_code, "account.fiscal.position", None).await
}

fn get_account_fiscal_position_func<'a>(recs: &'a Records, template_code: &'a str) -> BoxedTemplateFuture<'a> {
    Box::pin(async move { get_account_fiscal_position_body(recs, template_code).await.map(Some) })
}

method! {
    /// `_get_account_fiscal_position(self, template_code)`
    /// (chart_template.py:1177), `@template(model='account.fiscal.position')`.
    pub async fn _get_account_fiscal_position(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_code: String = p.get("template_code", String::new())?;
        p.done()?;
        let data = get_account_fiscal_position_body(recs, &template_code).await?;
        Ok(Ret::Value(Value::Object(data)))
    }
}

/// The body of `_get_account_journal` (chart_template.py:1181):
/// `@template(model='account.journal')` — the journals every localization
/// starts with.
async fn get_account_journal_body(_recs: &Records, _template_code: &str) -> OdooResult<Object> {
    let mut data = Object::new();
    data.insert(
        "sale".into(),
        v!({"name": "Sales", "type": "sale", "code": "INV", "show_on_dashboard": true, "color": 11, "sequence": 5}),
    );
    data.insert(
        "purchase".into(),
        v!({"name": "Purchases", "type": "purchase", "code": "BILL", "show_on_dashboard": true, "color": 11, "sequence": 6}),
    );
    data.insert(
        "general".into(),
        v!({"name": "Miscellaneous Operations", "type": "general", "code": "MISC", "show_on_dashboard": false, "sequence": 9}),
    );
    data.insert(
        "exch".into(),
        v!({"name": "Exchange Difference", "type": "general", "code": "EXCH", "show_on_dashboard": false}),
    );
    data.insert(
        "caba".into(),
        v!({"name": "Cash Basis Taxes", "type": "general", "code": "CABA", "show_on_dashboard": false}),
    );
    data.insert(
        "bank".into(),
        v!({"name": "Bank", "type": "bank", "show_on_dashboard": true, "sequence": 7}),
    );
    data.insert(
        "inventory_valuation".into(),
        v!({"name": "Inventory Valuation", "code": "STJ", "type": "general", "sequence": 10, "show_on_dashboard": false}),
    );
    Ok(data)
}

fn get_account_journal_func<'a>(recs: &'a Records, template_code: &'a str) -> BoxedTemplateFuture<'a> {
    Box::pin(async move { get_account_journal_body(recs, template_code).await.map(Some) })
}

method! {
    /// `_get_account_journal(self, template_code)` (chart_template.py:1181),
    /// `@template(model='account.journal')`.
    pub async fn _get_account_journal(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_code: String = p.get("template_code", String::new())?;
        p.done()?;
        let data = get_account_journal_body(recs, &template_code).await?;
        Ok(Ret::Value(Value::Object(data)))
    }
}

/// The body of `_get_account_res_company` (chart_template.py:1234):
/// `@template(model='res.company')`.
async fn get_account_res_company_body(recs: &Records, _template_code: &str) -> OdooResult<Object> {
    let company_id = odoo_value_int_of(&recs.env().company().await?)?;
    let mut company_data = Object::new();
    company_data.insert("account_stock_journal_id".into(), v!("inventory_valuation"));
    let mut data = Object::new();
    data.insert(company_id.to_string(), Value::Object(company_data));
    Ok(data)
}

fn get_account_res_company_func<'a>(recs: &'a Records, template_code: &'a str) -> BoxedTemplateFuture<'a> {
    Box::pin(async move { get_account_res_company_body(recs, template_code).await.map(Some) })
}

method! {
    /// `_get_account_res_company(self, template_code)` (chart_template.py:1234),
    /// `@template(model='res.company')`.
    pub async fn _get_account_res_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_code: String = p.get("template_code", String::new())?;
        p.done()?;
        let data = get_account_res_company_body(recs, &template_code).await?;
        Ok(Ret::Value(Value::Object(data)))
    }
}

/// The body of `_get_account_reconcile_model` (chart_template.py:1242):
/// `@template(model='account.reconcile.model')` — the internal transfer and
/// bank fees reconciliation models.
async fn get_account_reconcile_model_body(_recs: &Records, _template_code: &str) -> OdooResult<Object> {
    let mut data = Object::new();
    data.insert(
        "internal_transfer_reco".into(),
        v!({
            "name": "Internal Transfers",
            "line_ids": v!([v!([0, 0, vals! {"amount_type": "percentage", "amount_string": "100", "label": "Internal Transfers"}])]),
        }),
    );
    data.insert(
        "bank_fees_reco".into(),
        v!({
            "name": "Bank Fees",
            "match_label": "contains",
            "match_label_param": "Bank Fees",
            "line_ids": v!([v!([0, 0, vals! {"label": "Bank Fees", "amount_type": "percentage", "amount_string": "100"}])]),
        }),
    );
    Ok(data)
}

fn get_account_reconcile_model_func<'a>(recs: &'a Records, template_code: &'a str) -> BoxedTemplateFuture<'a> {
    Box::pin(async move { get_account_reconcile_model_body(recs, template_code).await.map(Some) })
}

method! {
    /// `_get_account_reconcile_model(self, template_code)`
    /// (chart_template.py:1242), `@template(model='account.reconcile.model')`.
    pub async fn _get_account_reconcile_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_code: String = p.get("template_code", String::new())?;
        p.done()?;
        let data = get_account_reconcile_model_body(recs, &template_code).await?;
        Ok(Ret::Value(Value::Object(data)))
    }
}

/// `record.id` of the env company, as the int the template data keys use (an
/// empty company is an internal error, like `int(False)` is not applicable in
/// the Python dict key position).
fn odoo_value_int_of(recs: &Records) -> OdooResult<i64> {
    match recs.ids().first() {
        Some(id) => id
            .as_i64()
            .ok_or_else(|| OdooError::internal("the env company is not saved")),
        None => Err(OdooError::internal("KeyError: the env company is empty")),
    }
}

use std::future::Future;
use std::pin::Pin;

#[cfg(test)]
mod tests {
    use super::*;

    /// A null-cursor environment carrying the (method-less) chart template
    /// model — the template function bodies never touch the recordset.
    fn null_env(dbname: &str) -> odoo_orm::environments::Environment {
        let mut registry = odoo_orm::registry::Registry::init(dbname, Vec::new());
        let class = odoo_orm::model_class::ModelClass::new(
            "account.chart.template",
            odoo_orm::model_class::ModelMeta::new("account.chart.template"),
        );
        registry.set_model("account.chart.template", std::sync::Arc::new(class));
        odoo_orm::environments::Environment::null_cursor(std::sync::Arc::new(registry))
    }

    /// `_get_account_journal` (chart_template.py:1181-1231): the journals
    /// every localization starts with, translated labels included.
    #[tokio::test]
    async fn test_get_account_journal() {
        let env = null_env("test_db_journal");
        let recs = env.model("account.chart.template");
        let data = get_account_journal_body(&recs, "generic_coa").await.expect("journal data");
        // the Python dict, in order
        let keys: Vec<&str> = data.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            ["sale", "purchase", "general", "exch", "caba", "bank", "inventory_valuation"],
        );
        assert_eq!(data.get("sale").and_then(|j| j.get("name")), Some(&v!("Sales")));
        assert_eq!(data.get("sale").and_then(|j| j.get("code")), Some(&v!("INV")));
        assert_eq!(data.get("sale").and_then(|j| j.get("sequence")), Some(&v!(5)));
        assert_eq!(data.get("purchase").and_then(|j| j.get("code")), Some(&v!("BILL")));
        assert_eq!(data.get("general").and_then(|j| j.get("sequence")), Some(&v!(9)));
        assert_eq!(data.get("bank").and_then(|j| j.get("type")), Some(&v!("bank")));
        assert_eq!(
            data.get("inventory_valuation").and_then(|j| j.get("code")),
            Some(&v!("STJ")),
        );
        // show_on_dashboard flags
        assert_eq!(data.get("bank").and_then(|j| j.get("show_on_dashboard")), Some(&v!(true)));
        assert_eq!(data.get("exch").and_then(|j| j.get("show_on_dashboard")), Some(&v!(false)));
        // the caba and exch journals have no sequence in the Python source
        assert!(data.get("exch").map(|j| j.get("sequence").is_none()).unwrap_or(false));
    }

    /// `_get_account_reconcile_model` (chart_template.py:1242-1266): the
    /// internal transfer and bank fees reconciliation models.
    #[tokio::test]
    async fn test_get_account_reconcile_model() {
        let env = null_env("test_db_reco");
        let recs = env.model("account.chart.template");
        let data = get_account_reconcile_model_body(&recs, "generic_coa").await.expect("reco data");
        assert_eq!(data.len(), 2);
        let transfer = data.get("internal_transfer_reco").and_then(Value::as_object).expect("transfer");
        assert_eq!(transfer.get("name"), Some(&v!("Internal Transfers")));
        let line_ids = transfer.get("line_ids").and_then(Value::as_slice).expect("line ids");
        assert_eq!(line_ids.len(), 1);
        let (command, id, values) = super::super::command_parts(&line_ids[0]).expect("command");
        assert_eq!(command, 0); // Command.create
        assert_eq!(*id, v!(0));
        let values = values.expect("create values");
        assert_eq!(values.get("amount_type"), Some(&v!("percentage")));
        assert_eq!(values.get("amount_string"), Some(&v!("100")));
        assert_eq!(values.get("label"), Some(&v!("Internal Transfers")));

        let bank_fees = data.get("bank_fees_reco").and_then(Value::as_object).expect("bank fees");
        assert_eq!(bank_fees.get("name"), Some(&v!("Bank Fees")));
        assert_eq!(bank_fees.get("match_label"), Some(&v!("contains")));
        assert_eq!(bank_fees.get("match_label_param"), Some(&v!("Bank Fees")));
    }
}
