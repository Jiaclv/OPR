//! Port of `odoo/addons/account/models/product.py` (715 lines),
//! `product_catalog_line_mixin.py` (46), `product_catalog_mixin.py` (303),
//! `res_config_settings.py` (347) and `res_country_group.py` (12)
//! (unit account-mdl-product).
//!
//! All the classes of the five files are pure `_inherit` extensions of models
//! defined by other units/addons (`product.category`, `product.template`,
//! `product.product`, the two `product.catalog.*.mixin` of the product addon,
//! `res.config.settings`, `res.country.group`): each one is a
//! `ModelMeta::extending(..)` registering only the fields and the methods the
//! account addon adds.
//!
//! Submodules, by theme: [`template`] (the `ProductTemplate` extension
//! description) with the method bodies in [`template_methods`],
//! [`product_product`] ([`ProductProduct`]) with the bodies in
//! [`product_product_methods`], [`catalog`] (the two catalog mixins) and
//! [`config_settings`] ([`ResConfigSettings`]) with the bodies in
//! [`config_settings_methods`]. `ProductCategory` and `ResCountryGroup` only
//! add fields and live here.

#[path = "product/template.rs"]
pub mod template;
#[path = "product/template_methods.rs"]
pub mod template_methods;
#[path = "product/product_product.rs"]
pub mod product_product;
#[path = "product/product_product_methods.rs"]
pub mod product_product_methods;
#[path = "product/catalog.rs"]
pub mod catalog;
#[path = "product/config_settings.rs"]
pub mod config_settings;
#[path = "product/config_settings_methods.rs"]
pub mod config_settings_methods;

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldDef, MethodSpec};
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;
use odoo_tools::constants::IN_MAX;
use odoo_tools::misc::{split_every, CurrencyInfo, LangInfo};

// ---------------------------------------------------------------------------
// Module constants (product.py:10)
// ---------------------------------------------------------------------------

/// `ACCOUNT_DOMAIN` (product.py:10): the domain of the income/expense account
/// fields — no receivable/payable/cash/credit-card/off-balance account.
pub const ACCOUNT_DOMAIN: &str = "[('account_type', 'not in', \
    ('asset_receivable','liability_payable','asset_cash','liability_credit_card','off_balance'))]";

/// `PEPPOL_LIST` (company.py:49 of the account addon, imported by
/// res_config_settings.py:5): the countries where Peppol is accessible. The
/// constant belongs to the `ResCompany` extension of the account addon (unit
/// account-mdl-company); transcribed here because units cannot reference each
/// other — see the status file.
pub const PEPPOL_LIST: &[&str] = &[
    // PEPPOL_DEFAULT_COUNTRIES (company.py:37)
    "AT", "BE", "CH", "CY", "CZ", "DE", "DK", "EE", "ES", "FI",
    "FR", "IE", "IS", "LT", "LU", "LV", "MT", "NL", "NO", "SE",
    "SI", "SK",
    // + the rest of PEPPOL_LIST (company.py:50-52)
    "AD", "AL", "AX", "BA", "BG", "BL", "GB", "GF", "GP", "GR", "HR", "HU", "IT", "LI",
    "MC", "ME", "MF", "MK", "MQ", "NC", "PF", "PL", "PM", "PT", "RE", "RO", "RS", "SM",
    "TF", "TR", "VA", "WF", "YT",
];

// ---------------------------------------------------------------------------
// Shared helpers (the conventions of the dynamic calls between models; a
// per-unit copy of the helpers of account_move_6/util.rs and
// account_move_7/helpers.rs — see the status file for the integrator)
// ---------------------------------------------------------------------------

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` to the SQL layer).
pub(crate) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64().ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// The ids a dynamic-call argument stands for (an id, a list of those, or a
/// falsy value).
pub(crate) fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(_) | Value::Object(_) => {
            if let Ok(id) = Id::from_value(value) {
                ids.push(id);
            }
        }
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                for item in items {
                    if let Ok(id) = Id::from_value(item) {
                        ids.push(id);
                    }
                }
            }
        }
        _ => {}
    }
    ids
}

/// Browse the ids a dynamic-call argument stands for on ``model``.
pub(crate) fn recs_of_value(value: &Value, model: &Records) -> Records {
    model.browse(ids_of_value(value))
}

/// Python `.ids`: the ids of a recordset as a list of `Value`s.
pub(crate) fn ids_list_value_of(recs: &Records) -> Vec<Value> {
    recs.ids().iter().filter_map(|id| id.as_i64().map(Value::Int)).collect()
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

/// The id of a one-record recordset as the `Value` a dynamic call or a vals
/// dict carries (`False` for an empty recordset, like `record.id` in Python).
pub(crate) fn id_value(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
    }
}

/// The value of a dynamic-call result known to carry a value (`Ret::None`
/// reads as the falsy `False`, a recordset result as its ids).
pub(crate) fn into_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => rec_ids_value(&recs).unwrap_or(Value::Bool(false)),
    }
}

/// The recordset of a dynamic-call result that carries one. A value result is
/// read back as ids on ``model`` (the RPC shape of a recordset).
pub(crate) fn into_recs(ret: Ret, model: &Records) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(model.browse(())),
        Ret::Value(value) => Ok(recs_of_value(&value, model)),
    }
}

/// The `Value` of a dynamic call (`await call` + [`into_value`]).
pub(crate) async fn call_value(
    recs: &Records,
    method: &str,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<Value> {
    Ok(into_value(recs.call(method, args, kwargs).await?))
}

/// The dict a dynamic call returned.
pub(crate) async fn call_object(
    recs: &Records,
    method: &str,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<Object> {
    match recs.call(method, args, kwargs).await? {
        Ret::Value(value) => value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("{method} did not return a dict"))),
        _ => Err(OdooError::internal(format!("{method} did not return a dict"))),
    }
}

/// `await call`, expecting a bool result (`False`/`None` read as `false`).
pub(crate) async fn call_bool(
    recs: &Records,
    method: &str,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<bool> {
    Ok(call_value(recs, method, args, kwargs).await?.is_truthy())
}

/// The falsy results of the plan helpers: Python's `if not plan_values`
/// skips a `None` result and a falsy one (an empty dict is falsy).
pub(crate) fn truthy_opt(ret: Ret) -> Option<Value> {
    match ret {
        Ret::Value(value) if value.is_truthy() => Some(value),
        Ret::Records(recs) if !recs.is_empty() => rec_ids_value(&recs).ok(),
        _ => None,
    }
}

/// A command triple as the `Value` a one2many/many2many field expects.
pub(crate) fn command(cmd: odoo_orm::types::CommandValue) -> Value {
    let (code, id, value) = cmd;
    Value::from_vec(vec![Value::Int(code.code()), Value::Int(id), value])
}

/// `a == b` on two `Value`s where Python would compare loosely
/// (`document_tax_mode == 'tax_included'`): `None` never equals a string.
pub(crate) fn value_eq(a: &Value, b: &Value) -> bool {
    a.py_eq(b)
}

// ---------------------------------------------------------------------------
// Formatting helpers (`tools.misc.get_lang` / `format_amount`; a per-unit
// copy of the helpers of account_move_7/helpers.rs — see the status file)
// ---------------------------------------------------------------------------

/// The `LangInfo` of a `res.lang` data dict (`None` when the record has no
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

/// The language data of a code (`res.lang._get_data(code=...)`).
async fn lang_data_of_code(recs: &Records, code: &str) -> OdooResult<Object> {
    let kwargs = vals! {"code": code};
    match recs.model("res.lang").call("_get_data", &[], &kwargs).await? {
        Ret::Value(value) => Ok(value.as_object().cloned().unwrap_or_default()),
        _ => Ok(Object::new()),
    }
}

/// `tools.misc.get_lang(self.env)` (misc.py:1277): the context lang, then
/// `en_US`, then the built-in `en_US` data, like the base `res.lang` port.
pub(crate) async fn get_lang(recs: &Records) -> OdooResult<LangInfo> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(code) = recs.env().lang().await? {
        candidates.push(code);
    }
    candidates.push("en_US".to_string());
    for code in candidates {
        let data = lang_data_of_code(recs, &code).await?;
        if let Some(info) = lang_info_of_data(&data) {
            return Ok(info);
        }
    }
    Ok(LangInfo::default_en_us())
}

/// The `CurrencyInfo` of a `res.currency` record (the `currency` argument of
/// `odoo_tools::misc::format_amount`).
pub(crate) async fn currency_info_of(currency: &Records) -> OdooResult<CurrencyInfo> {
    let symbol = currency.get("symbol").await?;
    let symbol = symbol.as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let position = currency.get("position").await?.to_string();
    let decimal_places = currency.get("decimal_places").await?.as_i64().unwrap_or(0) as i32;
    Ok(CurrencyInfo { symbol, position, decimal_places })
}

/// `tools.misc.format_amount(self.env, amount, currency)` (misc.py:1608):
/// the default `lang_code=None`, `trailing_zeroes=True`.
pub(crate) async fn format_amount_env(
    recs: &Records,
    amount: f64,
    currency: &Records,
) -> OdooResult<String> {
    let lang = get_lang(recs).await?;
    let info = currency_info_of(currency).await?;
    odoo_tools::misc::format_amount(&lang, amount, &info, true)
}

/// `split_every(IN_MAX, self.ids)` and friends: the chunks of `IN_MAX` ids
/// the Python code loops over (product.py:276, 286, 550).
pub(crate) fn split_every_in_max(ids: Vec<i64>) -> Vec<Vec<i64>> {
    split_every(IN_MAX as usize, ids)
}

// ---------------------------------------------------------------------------
// `ProductCategory` (product.py:13): `_inherit = 'product.category'` — the
// accounting fields of the product category.
// ---------------------------------------------------------------------------

/// `class ProductCategory(models.Model)` (product.py:13). The fields are
/// company-dependent ("property_*") on `product.category`.
pub struct ProductCategory;

impl ModelDef for ProductCategory {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // a pure extension: no `_name`, only the `_inherit`
        ModelMeta::extending(&["product.category"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("property_account_income_categ_id", "account.account")
                .string("Income Account")
                .domain(DomainSpec::from(ACCOUNT_DOMAIN))
                .help("This account will be used when validating a customer invoice.")
                .tracking(true)
                .company_dependent()
                .ondelete("restrict"),
            FieldDef::many2one("property_account_expense_categ_id", "account.account")
                .string("Expense Account")
                .domain(DomainSpec::from(ACCOUNT_DOMAIN))
                .help("The expense is accounted for when a vendor bill is validated, except in anglo-saxon accounting with perpetual inventory valuation in which case the expense (Cost of Goods Sold account) is recognized at the customer invoice validation.")
                .tracking(true)
                .company_dependent()
                .ondelete("restrict"),
            FieldDef::selection(
                "property_valuation",
                odoo_orm::fields::SelectionSpec::Static(
                    [
                        ("periodic", "Periodic (at closing)"),
                        ("real_time", "Perpetual (at invoicing)"),
                    ]
                    .iter()
                    .map(|(v, l)| (v.to_string(), l.to_string()))
                    .collect(),
                ),
            )
            .string("Inventory Valuation")
            .help("Periodic: The accounting entries are suggested manually in the inventory valuation report.\n        Perpetual: An accounting entry is automatically created to value the inventory when a product is billed or invoiced.\n        ")
            .company_dependent()
            .copy(true)
            .tracking(true),
            FieldDef::many2one("property_stock_valuation_account_id", "account.account")
                .string("Stock Valuation Account")
                .help("When automated inventory valuation is enabled on a product, this account will hold the current value of the products.")
                .company_dependent()
                .ondelete("restrict")
                .check_company(true),
            FieldDef::boolean("property_stock_valuation_account_active")
                .string("Stock Valuation Account Active")
                .related("property_stock_valuation_account_id.active"),
            FieldDef::many2one("property_stock_journal", "account.journal")
                .string("Stock Journal")
                .help("When doing automated inventory valuation, this is the Accounting Journal in which entries will be automatically posted when stock moves are processed.")
                .company_dependent(),
            FieldDef::many2one("account_stock_variation_id", "account.account")
                .string("Stock Variation Account")
                .readonly(false)
                .related("property_stock_valuation_account_id.account_stock_variation_id"),
            FieldDef::boolean("account_stock_variation_active")
                .string("Stock Variation Account Active")
                .related("account_stock_variation_id.active"),
            FieldDef::selection(
                "property_cost_method",
                odoo_orm::fields::SelectionSpec::Static(
                    [
                        ("standard", "Standard Price"),
                        ("average", "Average Cost (AVCO)"),
                    ]
                    .iter()
                    .map(|(v, l)| (v.to_string(), l.to_string()))
                    .collect(),
                ),
            )
            .string("Costing Method")
            .help("Standard Price: The products are valued at their standard cost defined on the product.\n        Average Cost (AVCO): The products are valued at weighted average cost.\n        ")
            .company_dependent()
            .copy(true)
            .tracking(true)
            // `default=lambda self: self.env.company.cost_method`
            .default(MethodSpec::Default(Arc::new(|recs: &Records| {
                Box::pin(async move {
                    let company = recs.env().company().await?;
                    company.get("cost_method").await
                }) as odoo_orm::fields::BoxedFieldFuture<'_, Value>
            }))),
            FieldDef::many2one("property_price_difference_account_id", "account.account")
                .string("Price Difference Account")
                .help("With perpetual valuation, this account will hold the price difference between the standard price and the bill price.")
                .company_dependent()
                .ondelete("restrict")
                .check_company(true),
            FieldDef::boolean("property_price_difference_account_active")
                .string("Price Difference Account Active")
                .related("property_price_difference_account_id.active"),
        ]
    }
}

// ---------------------------------------------------------------------------
// `ResCountryGroup` (res_country_group.py:6): `_inherit = 'res.country.group'`.
// ---------------------------------------------------------------------------

/// `class ResCountryGroup(models.Model)` (res_country_group.py:6): the fiscal
/// exceptions of a country group.
pub struct ResCountryGroup;

impl ModelDef for ResCountryGroup {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.country.group"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::many2many("exclude_state_ids", "res.country.state", "", "", "")
            .string("Fiscal Exceptions")
            .help("Those states are ignored by the fiscal positions")]
    }
}

// ---------------------------------------------------------------------------
// The classes of this unit file, in the order of the Python files, for
// `models::all()`: the three classes of product.py, then the two mixins,
// then `res_config_settings.py` and `res_country_group.py`.
// ---------------------------------------------------------------------------

/// The model classes of this unit file, in the order of the Python files.
/// The task table calls them "6 classes"; product.py holds three of them
/// (`ProductCategory`, `ProductTemplate`, `ProductProduct`), each other file
/// one, for seven registrations in total.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(ProductCategory),
        Arc::new(template::ProductTemplate),
        Arc::new(product_product::ProductProduct),
        Arc::new(catalog::ProductCatalogLineMixin),
        Arc::new(catalog::ProductCatalogMixin),
        Arc::new(config_settings::ResConfigSettings),
        Arc::new(ResCountryGroup),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_seven_extensions_in_python_order() {
        let defs = defs();
        let inherits: Vec<Vec<String>> = defs.iter().map(|def| def.meta().inherit.clone()).collect();
        assert_eq!(
            inherits,
            vec![
                vec!["product.category".to_string()],
                vec!["product.template".to_string()],
                vec!["product.product".to_string()],
                vec!["product.catalog.line.mixin".to_string()],
                vec!["product.catalog.mixin".to_string()],
                vec!["res.config.settings".to_string()],
                vec!["res.country.group".to_string()],
            ]
        );
        // every one of them is a pure extension: no `_name`
        assert!(defs.iter().all(|def| def.meta().name.is_none()));
    }

    #[test]
    fn test_account_domain_is_the_python_constant() {
        // product.py:10
        assert_eq!(
            ACCOUNT_DOMAIN,
            "[('account_type', 'not in', ('asset_receivable','liability_payable','asset_cash',\
             'liability_credit_card','off_balance'))]"
        );
    }

    #[test]
    fn test_peppol_list_matches_the_company_py_constant() {
        // company.py:37-53: the 22 default countries then the 33 others
        assert_eq!(PEPPOL_LIST.len(), 22 + 33);
        for code in ["AT", "BE", "CH", "CY", "CZ", "DE", "DK", "EE", "ES", "FI", "FR", "IE",
            "IS", "LT", "LU", "LV", "MT", "NL", "NO", "SE", "SI", "SK"]
        {
            assert!(PEPPOL_LIST.contains(&code), "{code} is a PEPPOL default country");
        }
        for code in ["GB", "PL", "RO", "TR", "VA"] {
            assert!(PEPPOL_LIST.contains(&code), "{code} is in PEPPOL_LIST");
        }
        assert!(!PEPPOL_LIST.contains(&"US"));
        assert!(!PEPPOL_LIST.contains(&"CN"));
    }

    #[test]
    fn test_product_category_fields_match_the_python_definitions() {
        let fields = ProductCategory.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "property_account_income_categ_id",
                "property_account_expense_categ_id",
                "property_valuation",
                "property_stock_valuation_account_id",
                "property_stock_valuation_account_active",
                "property_stock_journal",
                "account_stock_variation_id",
                "account_stock_variation_active",
                "property_cost_method",
                "property_price_difference_account_id",
                "property_price_difference_account_active",
            ]
        );
        let field_of = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // the property_* fields are company dependent
        for name in [
            "property_account_income_categ_id",
            "property_account_expense_categ_id",
            "property_valuation",
            "property_stock_valuation_account_id",
            "property_stock_journal",
            "property_cost_method",
            "property_price_difference_account_id",
        ] {
            assert!(field_of(name).company_dependent, "{name} is company_dependent");
        }
        // the valuation selection and the copy/tracking flags
        assert!(field_of("property_valuation").copy == Some(true));
        assert!(field_of("property_cost_method").copy == Some(true));
        assert!(field_of("property_cost_method").has_tracking());
        assert!(field_of("property_valuation").has_tracking());
        // the related `*_active` fields keep their paths
        assert_eq!(
            field_of("property_stock_valuation_account_active").related.as_deref(),
            Some("property_stock_valuation_account_id.active")
        );
        assert_eq!(
            field_of("account_stock_variation_id").related.as_deref(),
            Some("property_stock_valuation_account_id.account_stock_variation_id")
        );
        // `default=lambda self: self.env.company.cost_method`
        assert!(matches!(field_of("property_cost_method").default,
            Some(MethodSpec::Default(_))));
    }

    #[test]
    fn test_res_country_group_field() {
        let fields = ResCountryGroup.fields();
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].name, "exclude_state_ids");
        assert_eq!(fields[0].comodel(), Some("res.country.state"));
        assert_eq!(fields[0].string.as_deref(), Some("Fiscal Exceptions"));
    }

    #[test]
    fn test_split_every_in_max_chunks() {
        // split_every(IN_MAX, ids) chunks the ids by IN_MAX = 1000
        let ids: Vec<i64> = (0..2501).collect();
        let chunks = split_every_in_max(ids);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].len(), 1000);
        assert_eq!(chunks[1].len(), 1000);
        assert_eq!(chunks[2].len(), 501);
        assert_eq!(chunks[0][0], 0);
        assert_eq!(chunks[2][500], 2500);
    }
}
