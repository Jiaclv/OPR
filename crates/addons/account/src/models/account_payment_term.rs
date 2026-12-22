//! Port of `odoo/addons/account/models/account_payment_term.py` and
//! `odoo/addons/account/models/account_reconcile_model.py` (unit
//! account-mdl-account_payment_term): `AccountPaymentTerm`
//! (`account.payment.term`), `AccountPaymentTermLine`
//! (`account.payment.term.line`), `AccountReconcileModelLine`
//! (`account.reconcile.model.line`) and `AccountReconcileModel`
//! (`account.reconcile.model`).
//!
//! The method bodies live in the submodules next to this file: `computes`
//! (the defaults and the compute methods of the payment term), `terms` (the
//! term distribution `_compute_terms` and its helpers), `checks` (the
//! payment-term constraints and the delete guard), `line` (the
//! `AccountPaymentTermLine` methods) and `reconcile_model` (the two
//! reconciliation models).

#[path = "account_payment_term/checks.rs"]
mod checks;
#[path = "account_payment_term/computes.rs"]
mod computes;
#[path = "account_payment_term/line.rs"]
mod line;
#[path = "account_payment_term/reconcile_model.rs"]
mod reconcile_model;
#[path = "account_payment_term/terms.rs"]
mod terms;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_tools::float_utils::RoundingMethod;
use odoo_tools::misc::{CurrencyInfo, LangInfo};

// ---------------------------------------------------------------------------
// Helpers shared by the submodules: the dynamic-call plumbing (a recordset
// travels through a dynamic call as ids, contract §13), the currency and
// cash-rounding calls, then the language and currency formatting of
// `tools.misc` (the env-resolution is the caller's job in the port, like in
// the other account units).
// ---------------------------------------------------------------------------

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(crate) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// `float(value)`: the f64 of a field value (`None` is a `TypeError` in
/// Python; `?` may not convert an `Option` in a method body).
pub(crate) fn f64_of(value: &Value, what: &str) -> OdooResult<f64> {
    value
        .to_f64()
        .ok_or_else(|| OdooError::internal(format!("{what} is not a float")))
}

/// `int(value)`: the i64 of a field value (`None` is a `TypeError` in
/// Python; `?` may not convert an `Option` in a method body).
pub(crate) fn i64_of(value: &Value, what: &str) -> OdooResult<i64> {
    value
        .to_i64()
        .ok_or_else(|| OdooError::internal(format!("{what} is not an int")))
}

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value).
pub(crate) fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, like a falsy Python recordset).
pub(crate) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(db_id(id)?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// `self.ids` as the list of int `Value`s a domain leaf or an SQL parameter
/// carries.
pub(crate) fn ids_value_list(recs: &Records) -> OdooResult<Vec<Value>> {
    Ok(recs.int_ids()?.into_iter().map(Value::Int).collect())
}

/// The id of a many2one target as the `Value` a `set`/vals dict carries
/// (`False` for an empty recordset, like `record.id` in Python).
pub(crate) fn id_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
    }
}

/// The recordset a dynamic-call value stands for (ids read back on the given
/// comodel, the RPC shape of a recordset; a falsy value gives an empty one).
pub(crate) fn recs_of_value(value: &Value, model: &Records, comodel: &str) -> Records {
    model.env().model(comodel).browse(ids_of_value(value))
}

/// The `Value` of a `Ret` known to carry one (`Ret::None` reads as the falsy
/// `False`; a recordset result reads as its ids — a `Records` cannot be
/// stored in a `Value`, contract §14).
pub(crate) fn into_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => rec_ids_value(&recs).unwrap_or(Value::Bool(false)),
    }
}

/// The `Value` a dynamic call returned, when it must carry one.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The dict a dynamic call returned.
pub(crate) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret {
        Ret::Value(value) => value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("{what} did not return a dict"))),
        _ => Err(OdooError::internal(format!("{what} did not return a dict"))),
    }
}

/// `await call` + [`ret_object`].
pub(crate) async fn call_object(
    recs: &Records,
    method: &str,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<Object> {
    ret_object(recs.call(method, args, kwargs).await?, method)
}

/// `currency.round(amount)` on a `res.currency` recordset.
pub(crate) async fn currency_round(currency: &Records, amount: f64) -> OdooResult<f64> {
    let rounded = ret_value(
        currency.call("round", &[v!(amount)], &Object::new()).await?,
        "res.currency.round",
    )?;
    rounded
        .to_f64()
        .ok_or_else(|| OdooError::internal("res.currency.round did not return a float"))
}

/// `currency.is_zero(amount)`.
pub(crate) async fn currency_is_zero(currency: &Records, amount: f64) -> OdooResult<bool> {
    Ok(ret_value(
        currency.call("is_zero", &[v!(amount)], &Object::new()).await?,
        "res.currency.is_zero",
    )?
    .is_truthy())
}

/// `cash_rounding.compute_difference(currency, amount)` on an
/// `account.cash.rounding` recordset.
pub(crate) async fn cash_rounding_compute_difference(
    cash_rounding: &Records,
    currency: &Records,
    amount: f64,
) -> OdooResult<f64> {
    let difference = ret_value(
        cash_rounding
            .call(
                "compute_difference",
                &[rec_ids_value(currency)?, v!(amount)],
                &Object::new(),
            )
            .await?,
        "account.cash.rounding.compute_difference",
    )?;
    difference
        .to_f64()
        .ok_or_else(|| OdooError::internal("compute_difference did not return a float"))
}

/// The `LangInfo` of the environment (`tools.misc.get_lang(self.env)`): the
/// context lang, then `en_US`, then the built-in `en_US` data.
pub(crate) async fn get_lang(recs: &Records) -> OdooResult<LangInfo> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(code) = recs.env().lang().await? {
        candidates.push(code);
    }
    candidates.push("en_US".to_string());
    for code in candidates {
        let data = call_object(&recs.model("res.lang"), "_get_data", &[], &vals! {"code": code}).await?;
        if let Some(info) = lang_info_of_data(&data) {
            return Ok(info);
        }
    }
    Ok(LangInfo::default_en_us())
}

/// The [`LangInfo`] of a `res.lang` data dict (`None` when the record has no
/// usable `code`).
fn lang_info_of_data(data: &Object) -> Option<LangInfo> {
    let field = |key: &str| data.get(key).map(Value::to_string);
    Some(LangInfo {
        id: data.get("id").and_then(Value::as_i64).unwrap_or(0),
        code: data.get("code")?.as_str()?.to_string(),
        date_format: field("date_format").unwrap_or_default(),
        time_format: field("time_format").unwrap_or_default(),
        decimal_point: field("decimal_point").unwrap_or_default(),
        thousands_sep: field("thousands_sep").unwrap_or_default(),
        grouping: field("grouping").unwrap_or_default(),
    })
}

/// The `CurrencyInfo` of a `res.currency` record (the `currency_obj` argument
/// of `formatLang` and the object `round`/`is_zero` are called on).
pub(crate) async fn currency_info(currency: &Records) -> OdooResult<CurrencyInfo> {
    let symbol = currency.get("symbol").await?;
    let symbol = symbol.as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let position = currency.get("position").await?.to_string();
    let decimal_places = currency.get("decimal_places").await?.as_i64().unwrap_or(0) as i32;
    Ok(CurrencyInfo { symbol, position, decimal_places })
}

/// `tools.misc.formatLang(self.env, value, currency_obj=currency)`
/// (misc.py:955): the default `digits=2`, `grouping=True`, `dp=None`,
/// `rounding_method='HALF-EVEN'`, `rounding_unit='decimals'`.
pub(crate) async fn format_lang_with_currency(
    recs: &Records,
    value: f64,
    currency: &Records,
) -> OdooResult<String> {
    let lang = get_lang(recs).await?;
    let info = currency_info(currency).await?;
    odoo_tools::misc::format_lang(&lang, value, 2, true, None, Some(&info), RoundingMethod::HalfEven, "decimals")
}

/// `tools.misc.format_date(self.env, date)` (misc.py:843): the date in the
/// environment language's `date_format` (an empty string for a falsy date).
pub(crate) async fn format_date_value(recs: &Records, date: &Value) -> OdooResult<String> {
    let lang = get_lang(recs).await?;
    odoo_tools::misc::format_date(date, &lang, None)
}

// ---------------------------------------------------------------------------
// `AccountPaymentTerm` (account_payment_term.py:9).
// ---------------------------------------------------------------------------

/// `class AccountPaymentTerm(models.Model)` (account_payment_term.py:9):
/// the payment terms (`_name = 'account.payment.term'`), with the installment
/// lines and the early-payment discount.
pub struct AccountPaymentTerm;

impl ModelDef for AccountPaymentTerm {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.payment.term") // _name
            .description("Payment Terms")       // _description
            .order("sequence, id")              // _order
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Payment Terms").translate(true).required(true),
            FieldDef::boolean("active").default(v!(true)).help(
                "If the active field is set to False, it will allow you to hide the payment terms without removing it.",
            ),
            FieldDef::html("note").string("Description on the Invoice").translate(true),
            FieldDef::one2many("line_ids", "account.payment.term.line", "payment_id")
                .string("Terms")
                .copy(true)
                .default("_default_line_ids"),
            FieldDef::many2one("company_id", "res.company").string("Company"),
            FieldDef::char("fiscal_country_codes").compute("_compute_fiscal_country_codes"),
            FieldDef::integer("sequence").required(true).default(v!(10)),
            // `compute_sql='_compute_sql_currency_id'` has no `FieldDef` slot
            // yet; the method is registered (see the status file).
            FieldDef::many2one("currency_id", "res.currency")
                .compute("_compute_currency_id")
                .compute_sudo(true),
            FieldDef::boolean("display_on_invoice").string("Show installment dates").default(v!(true)),
            FieldDef::monetary("example_amount", "currency_id")
                .default(v!(1000))
                .store(false)
                .readonly(true),
            FieldDef::date("example_date").string("Date example").default("_default_example_date").store(false),
            FieldDef::boolean("example_invalid").compute("_compute_example_invalid"),
            FieldDef::html("example_preview").compute("_compute_example_preview"),
            FieldDef::html("example_preview_discount").compute("_compute_example_preview"),
            FieldDef::float("discount_percentage").string("Discount %")
                .help("Early Payment Discount granted for this payment term")
                .default(v!(2.0)),
            FieldDef::integer("discount_days").string("Discount Days")
                .help("Number of days before the early payment proposition expires")
                .default(v!(10)),
            FieldDef::selection(
                "early_pay_discount_computation",
                SelectionSpec::Static(vec![
                    ("included".into(), "On early payment".into()),
                    ("excluded".into(), "Never".into()),
                    ("mixed".into(), "Always (upon invoice)".into()),
                ]),
            )
            .string("Cash Discount Tax Reduction")
            .readonly(false)
            .store(true)
            .compute("_compute_discount_computation"),
            FieldDef::boolean("early_discount").string("Early Discount"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_default_line_ids", computes::_default_line_ids),
            Method::new("_default_example_date", computes::_default_example_date),
            // @api.depends('company_id') @api.depends_context('allowed_company_ids')
            Method::new("_compute_fiscal_country_codes", computes::_compute_fiscal_country_codes)
                .depends(&["company_id"])
                .depends_context(&["allowed_company_ids"]),
            // @api.depends_context('company') @api.depends('company_id')
            Method::new("_compute_currency_id", computes::_compute_currency_id)
                .depends_context(&["company"])
                .depends(&["company_id"]),
            Method::new("_compute_sql_currency_id", computes::_compute_sql_currency_id),
            Method::new("_get_amount_due_after_discount", terms::_get_amount_due_after_discount),
            // @api.depends('company_id')
            Method::new("_compute_discount_computation", computes::_compute_discount_computation)
                .depends(&["company_id"]),
            // @api.depends('line_ids')
            Method::new("_compute_example_invalid", computes::_compute_example_invalid).depends(&["line_ids"]),
            Method::new("_compute_example_preview", computes::_compute_example_preview).depends(&[
                "currency_id",
                "example_amount",
                "example_date",
                "line_ids.value",
                "line_ids.value_amount",
                "line_ids.nb_days",
                "early_discount",
                "discount_percentage",
                "discount_days",
            ]),
            // @api.model
            Method::new("_get_amount_by_date", terms::_get_amount_by_date).model(),
            // @api.constrains('line_ids', 'early_discount')
            Method::new("_check_lines", checks::_check_lines).constrains(&["line_ids", "early_discount"]),
            Method::new("_compute_terms", terms::_compute_terms),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_except_referenced_terms", checks::_unlink_except_referenced_terms)
                .ondelete(false),
            Method::new("_get_last_discount_date", terms::_get_last_discount_date),
            Method::new("_get_last_discount_date_formatted", terms::_get_last_discount_date_formatted),
        ]
    }
}

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(AccountPaymentTerm),
        Arc::new(line::AccountPaymentTermLine),
        Arc::new(reconcile_model::AccountReconcileModelLine),
        Arc::new(reconcile_model::AccountReconcileModel),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_describes_the_python_classes() {
        let term = AccountPaymentTerm;
        assert_eq!(term.module(), "account");
        let meta = term.meta();
        assert_eq!(meta.name.as_deref(), Some("account.payment.term"));
        assert_eq!(meta.description.as_deref(), Some("Payment Terms"));
        // `_order = "sequence, id"`
        assert_eq!(meta.order.as_deref(), Some("sequence, id"));

        let fields = term.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name", "active", "note", "line_ids", "company_id", "fiscal_country_codes", "sequence",
                "currency_id", "display_on_invoice", "example_amount", "example_date", "example_invalid",
                "example_preview", "example_preview_discount", "discount_percentage", "discount_days",
                "early_pay_discount_computation", "early_discount",
            ]
        );
        // the one2many to the lines: comodel, inverse, copy
        let line_ids = fields.iter().find(|f| f.name == "line_ids").unwrap();
        assert_eq!(line_ids.comodel().map(str::to_string), Some("account.payment.term.line".to_string()));
        assert_eq!(line_ids.copy, Some(true));
        // `store=False` example fields
        let example_amount = fields.iter().find(|f| f.name == "example_amount").unwrap();
        assert_eq!(example_amount.store, Some(false));
        assert_eq!(example_amount.readonly, Some(true));
        // `compute_sudo=True` on currency_id
        let currency_id = fields.iter().find(|f| f.name == "currency_id").unwrap();
        assert_eq!(currency_id.compute_sudo, Some(true));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = AccountPaymentTerm.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_default_line_ids", "_default_example_date", "_compute_fiscal_country_codes",
                "_compute_currency_id", "_compute_sql_currency_id", "_get_amount_due_after_discount",
                "_compute_discount_computation", "_compute_example_invalid", "_compute_example_preview",
                "_get_amount_by_date", "_check_lines", "_compute_terms",
                "_unlink_except_referenced_terms", "_get_last_discount_date",
                "_get_last_discount_date_formatted",
            ]
        );
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        // `@api.model`
        assert!(flags_of("_get_amount_by_date").model);
        // `@api.constrains('line_ids', 'early_discount')`
        assert_eq!(flags_of("_check_lines").constrains, vec!["line_ids", "early_discount"]);
        // `@api.ondelete(at_uninstall=False)`
        assert_eq!(
            flags_of("_unlink_except_referenced_terms").ondelete.map(|flag| flag.at_uninstall),
            Some(false),
        );
        // `@api.depends('company_id')` + `@api.depends_context('allowed_company_ids')`
        let fiscal = flags_of("_compute_fiscal_country_codes");
        assert_eq!(fiscal.depends, vec!["company_id"]);
        assert_eq!(fiscal.depends_context, vec!["allowed_company_ids"]);
        // `@api.depends_context('company')` + `@api.depends('company_id')`
        let currency = flags_of("_compute_currency_id");
        assert_eq!(currency.depends_context, vec!["company"]);
        assert_eq!(currency.depends, vec!["company_id"]);
    }

    #[test]
    fn test_defs_lists_the_classes_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                Some("account.payment.term".to_string()),
                Some("account.payment.term.line".to_string()),
                Some("account.reconcile.model.line".to_string()),
                Some("account.reconcile.model".to_string()),
            ]
        );
    }
}
