//! Port of `odoo/addons/account/models/account_account.py` lines 1-1288
//! (unit account-mdl-account_account).
//!
//! This file holds the module-level constants and the *defining* `ModelDef`
//! of `AccountAccount` (its fields plus the methods whose `def` lies in
//! lines 1-1288). The `_action_unmerge` machinery (lines 1290-1560) belongs
//! to unit account-mdl-account_account_2 (`account_account_2.rs`), which
//! registers it on the same model through `ModelMeta::extending`.
//!
//! Submodules, by theme (Python order is kept inside each of them):
//! - [`checks`]: the `@api.constrains` methods and `_check_company_domain`;
//! - [`compute`]: the compute / search-of-computed methods;
//! - [`opening`]: the opening debit/credit inverses and the precommit hook;
//! - [`search`]: `_search`, `name_search`, the code generators;
//! - [`crud`]: `create` / `write` / `load` / `copy_data`, the onchange
//!   methods, the unlink guards and the server actions.

use std::sync::{Arc, LazyLock};

use odoo::prelude::*;
use regex::Regex;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{ComputeSqlFn, ComputeSqlSpec, FieldDef, IndexSpec, MethodSpec, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::query::TableSQL;

// The submodules carry explicit `#[path]` attributes: the unit crate includes
// this file through a `#[path]` on `mod account_account`, which makes implicit
// submodule resolution look next to the including file instead of next to
// this one. With the explicit paths, both the unit crate and the real crate
// (`src/models.rs` doing a plain `pub mod account_account;`) resolve the same
// files.
#[path = "account_account/checks.rs"]
mod checks;
#[path = "account_account/compute.rs"]
mod compute;
#[path = "account_account/crud.rs"]
mod crud;
#[path = "account_account/opening.rs"]
mod opening;
#[path = "account_account/search.rs"]
mod search;

// The method implementations of the submodules, for `methods()` below.
use checks::*;
use compute::*;
use crud::*;
use opening::*;
use search::*;

// ---------------------------------------------------------------------------
// Module-level constants (account_account.py:16-22).
// ---------------------------------------------------------------------------

/// `ACCOUNT_REGEX` (account_account.py:16): splits an account name into its
/// code part (a word containing a digit) and the rest. Group 1 is `None`
/// when the name holds no digit, like Python's optional group.
pub static ACCOUNT_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:(\S*\d+\S*))?(.*)").unwrap());

/// `ACCOUNT_CODE_REGEX` (account_account.py:17): the characters a code may
/// use.
pub static ACCOUNT_CODE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9.-]+$").unwrap());

/// `ACCOUNT_CODE_NUMBER_REGEX` (account_account.py:18): the last number of a
/// code, as `(prefix, digits, suffix)` — the groups are lazy and anchored at
/// the end, so `digits` is the rightmost digit run.
pub static ACCOUNT_CODE_NUMBER_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(.*?)(\d*)(\D*?)$").unwrap());

/// `ACCOUNT_TYPE_TO_JOURNAL_TYPE` (account_account.py:19): the journal type
/// created for the account types that imply one.
pub static ACCOUNT_TYPE_TO_JOURNAL_TYPE: &[(&str, &str)] =
    &[("asset_cash", "bank"), ("liability_credit_card", "credit")];

/// `ACCOUNT_TYPE_TO_JOURNAL_TYPE.get(account_type)`.
pub(crate) fn account_type_to_journal_type(account_type: &str) -> Option<&'static str> {
    ACCOUNT_TYPE_TO_JOURNAL_TYPE
        .iter()
        .find(|(key, _)| *key == account_type)
        .map(|(_, value)| *value)
}

/// The `selection` of `account_type` (account_account.py:66-88).
pub static ACCOUNT_TYPES: &[(&str, &str)] = &[
    ("asset_receivable", "Receivable"),
    ("asset_cash", "Bank and Cash"),
    ("asset_current", "Current Assets"),
    ("asset_non_current", "Non-current Assets"),
    ("asset_prepayments", "Prepayments"),
    ("asset_fixed", "Fixed Assets"),
    ("liability_payable", "Payable"),
    ("liability_credit_card", "Credit Card"),
    ("liability_current", "Current Liabilities"),
    ("liability_non_current", "Non-current Liabilities"),
    ("equity", "Equity"),
    ("equity_unaffected", "Current Year Earnings"),
    ("equity_retained", "Retained Earnings"),
    ("income", "Income"),
    ("income_other", "Other Income"),
    ("expense", "Expenses"),
    ("expense_other", "Other Expenses"),
    ("expense_depreciation", "Depreciation"),
    ("expense_direct_cost", "Cost of Revenue"),
    ("off_balance", "Off-Balance Sheet"),
];

/// The `selection` of `internal_group` (account_account.py:99-107).
pub static INTERNAL_GROUPS: &[(&str, &str)] = &[
    ("equity", "Equity"),
    ("asset", "Asset"),
    ("liability", "Liability"),
    ("income", "Income"),
    ("expense", "Expense"),
    ("off", "Off Balance"),
];

/// The `SelectionSpec` of a static list of pairs.
pub(crate) fn selection_pairs(pairs: &[(&str, &str)]) -> SelectionSpec {
    SelectionSpec::Static(pairs.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect())
}

/// The value of a `Ret`, for the methods that return one.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// `compute=lambda self: self._compute_field_path('code')`: the compute
/// closure of `code_path` / `name_path`, bound to the path field name.
fn field_path_compute(fname: &'static str) -> MethodSpec {
    MethodSpec::Closure(Arc::new(
        move |recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx| {
            Box::pin(async move {
                recs.call("_compute_field_path", &[Value::from(fname)], &Object::new())
                    .await
            })
        },
    ))
}

/// `compute_sql=lambda self, table: self._compute_sql_field_path(table, 'code')`
/// (account_account.py:51, 59): the `compute_sql` closure of `code_path` /
/// `name_path`, bound to the path field name.
fn field_path_compute_sql(fname: &'static str) -> ComputeSqlSpec {
    let producer: ComputeSqlFn = Arc::new(move |recs: &Records, table: &TableSQL| {
        Box::pin(async move { compute::compute_sql_field_path(recs, table, fname).await })
    });
    ComputeSqlSpec::Closure(producer)
}

/// `default=lambda self: len(self.env.user.company_ids) > 1`: the default of
/// `display_mapping_tab`.
fn default_display_mapping_tab() -> MethodSpec {
    MethodSpec::Default(Arc::new(|recs: &Records| {
        Box::pin(async move {
            // Python: `len(self.env.user.company_ids) > 1`
            let company_ids = recs.env().user().recs("company_ids").await?;
            Ok(Value::from(company_ids.len() > 1))
        })
    }))
}

/// `default=lambda self: self.env.company`: the default of `company_ids`.
/// Python returns a recordset; the m2many cache shape is the list of ids
/// (contract §13), which is what the port returns.
fn default_company_ids() -> MethodSpec {
    MethodSpec::Default(Arc::new(|recs: &Records| {
        Box::pin(async move {
            let company = recs.env().company().await?;
            Ok(Value::from_vec(company.ids().iter().map(Id::to_value)))
        })
    }))
}

// ---------------------------------------------------------------------------
// `AccountAccount` (account_account.py:25): one struct per Python class.
// ---------------------------------------------------------------------------

pub struct AccountAccount;

impl ModelDef for AccountAccount {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = 'account.account'`, `_inherit = ['mail.thread',
        // 'mail.activity.mixin']` — the class *defines* the model and
        // *inherits* the two abstract mixins.
        ModelMeta {
            inherit: vec!["mail.thread".to_string(), "mail.activity.mixin".to_string()],
            ..ModelMeta::new("account.account")
        }
        .description("Account")                                 // _description
        .order("code_path, account_type, name_path, id")        // _order
        .parent_store()                                          // _parent_store = True
        .check_company_auto(true)                                // _check_company_auto = True
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Account Name").required(true)
                .index(IndexSpec::Trigram).tracking(true).translate(true),
            FieldDef::text("description").translate(true),
            FieldDef::many2one("currency_id", "res.currency").string("Account Currency").tracking(true)
                .help("Forces all journal items in this account to have a specific currency (i.e. bank journals). If no currency is set, entries can use any currency."),
            FieldDef::many2one("company_currency_id", "res.currency")
                .compute("_compute_company_currency_id")
                .compute_sql("_compute_sql_company_currency_id")
                .compute_sudo(true),
            FieldDef::char("company_fiscal_country_code").compute("_compute_company_fiscal_country_code"),
            FieldDef::char("code").string("Code").size(64).tracking(true)
                .compute("_compute_code").inverse("_inverse_code")
                .compute_sql("_compute_sql_code")
                .compute_sudo(true),
            FieldDef::char("code_store").company_dependent(),
            FieldDef::char("placeholder_code").string("Display code")
                .compute("_compute_placeholder_code").search("_search_placeholder_code")
                .compute_sql("_compute_sql_placeholder_code")
                .compute_sudo(true),
            FieldDef::char("code_path")
                .compute(field_path_compute("code"))
                // `compute_sql=lambda self, table: self._compute_sql_field_path(table, 'code')`
                .compute_sql(field_path_compute_sql("code"))
                .depends(&["code", "parent_ids"]).depends_context(&["company"]).compute_sudo(true)
                .help("similar to parent path but with codes instead of ids, used to order accounts"),
            FieldDef::char("name_path")
                .compute(field_path_compute("name"))
                .compute_sql(field_path_compute_sql("name"))
                .depends(&["name", "parent_ids"]).compute_sudo(true)
                .help("similar to parent path but with names instead of ids, used to order and search accounts"),
            FieldDef::boolean("active").default(v!(true)).tracking(true),
            FieldDef::boolean("used").compute("_compute_used").compute_sql("_compute_sql_used").compute_sudo(true),
            FieldDef::selection("account_type", selection_pairs(ACCOUNT_TYPES)).string("Type").tracking(true)
                .required(true)
                .compute("_compute_account_type").store(true).readonly(false).precompute(true).index(true)
                .help("Account Type is used for information purpose, to generate country-specific legal reports, and set the rules to close a fiscal year and generate opening entries."),
            FieldDef::boolean("include_initial_balance").string("Bring Accounts Balance Forward")
                .help("Used in reports to know if we should consider journal items from the beginning of time instead of from the fiscal year only. Account types that should be reset to zero at each new fiscal year (like expenses, revenue..) should not have this option set.")
                .compute("_compute_include_initial_balance").search("_search_include_initial_balance"),
            FieldDef::selection("internal_group", selection_pairs(INTERNAL_GROUPS)).string("Internal Group")
                .compute("_compute_internal_group").compute_sql("_compute_sql_internal_group").compute_sudo(true),
            FieldDef::boolean("reconcile").string("Payment Reconciliation").tracking(true)
                .compute("_compute_reconcile").store(true).readonly(false).precompute(true)
                .help("This account is used in bank reconciliation. Currency rate difference entries will be automatically created if needed."),
            FieldDef::many2many("tax_ids", "account.tax", "account_account_tax_default_rel", "account_id", "tax_id")
                .string("Default Taxes")
                .check_company(true)
                .context(vals! {"append_fields": v!(["type_tax_use", "company_id"])}),
            FieldDef::text("note").string("Internal Notes").tracking(true),
            FieldDef::many2many("company_ids", "res.company", "", "", "")
                .string("Companies").required(true).readonly(false)
                .default(default_company_ids()),
            FieldDef::one2many("code_mapping_ids", "account.code.mapping", "account_id"),
            FieldDef::many2many("tag_ids", "account.account.tag", "account_account_account_tag", "", "")
                .compute("_compute_account_tags").readonly(false).store(true).precompute(true)
                .string("Tags")
                .help("Optional tags you may want to assign for custom reporting")
                .ondelete("restrict")
                .tracking(true),
            FieldDef::many2one("root_id", "account.root")
                .compute("_compute_account_root").search("_search_account_root")
                .compute_sql("_compute_sql_account_root")
                .compute_sudo(true),
            FieldDef::many2one("parent_id", "account.account")
                .string("Parent Account")
                .domain("['!', ('id', 'child_of', id)]")
                .ondelete("restrict")
                .context(vals! {"active_test": false})
                .check_company(true),
            FieldDef::char("parent_path").index(true),
            FieldDef::many2many("parent_ids", "account.account", "", "", "")
                .compute("_compute_parent_ids").compute_sudo(true)
                .context(vals! {"active_test": false}),
            FieldDef::monetary("opening_debit", "company_currency_id").string("Opening Debit")
                .compute("_compute_opening_debit_credit").inverse("_set_opening_debit"),
            FieldDef::monetary("opening_credit", "company_currency_id").string("Opening Credit")
                .compute("_compute_opening_debit_credit").inverse("_set_opening_credit"),
            FieldDef::monetary("opening_balance", "company_currency_id").string("Opening Balance")
                .compute("_compute_opening_debit_credit").inverse("_set_opening_balance"),
            FieldDef::monetary("current_balance", "company_currency_id").compute("_compute_current_balance"),
            FieldDef::integer("related_taxes_amount")
                .compute("_compute_related_taxes_amount")
                .compute_sql("_compute_sql_related_taxes_amount")
                .compute_sudo(true),
            FieldDef::boolean("non_trade").default(v!(false))
                .help("If set, this account will belong to Non Trade Receivable/Payable in reports and filters.\nIf not, this account will belong to Trade Receivable/Payable in reports and filters."),
            // Form view: show code mapping tab or not
            FieldDef::boolean("display_mapping_tab")
                .default(default_display_mapping_tab()).store(false),
            FieldDef::many2one("account_stock_variation_id", "account.account").string("Variation Account")
                .help("At closing, register the inventory variation of the period into a specific account"),
            FieldDef::boolean("account_stock_variation_active")
                .related("account_stock_variation_id.active").string("Variation Account Active"),
            FieldDef::many2one("account_stock_expense_id", "account.account").string("Expense Account")
                .help("Counterpart used at closing for accounting adjustments to inventory valuation."),
            FieldDef::boolean("account_stock_expense_active")
                .related("account_stock_expense_id.active").string("Expense Account Active"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // _check_company_domain = models.check_companies_domain_parent_of
            Method::new("_check_company_domain", _check_company_domain),
            // @api.constrains methods
            Method::new("_check_reconcile", _check_reconcile).constrains(&["account_type", "reconcile"]),
            Method::new("_constrains_reconcile", _constrains_reconcile)
                .constrains(&["reconcile", "account_type", "tax_ids"]),
            Method::new("_check_journal_consistency", _check_journal_consistency).constrains(&["currency_id"]),
            Method::new("_check_company_consistency", _check_company_consistency)
                .constrains(&["company_ids", "account_type"]),
            Method::new("_check_account_type_sales_purchase_journal", _check_account_type_sales_purchase_journal)
                .constrains(&["account_type"]),
            Method::new("_check_account_code", _check_account_code).constrains(&["code"]),
            Method::new("_check_account_is_bank_journal_bank_account", _check_account_is_bank_journal_bank_account)
                .constrains(&["account_type"]),
            // computes and their search counterparts, with the `compute_sql`
            // hooks registered on the table token (the field machinery
            // dispatches them through `FieldDef::compute_sql`)
            Method::new("_compute_code", _compute_code).depends_context(&["company"]).depends(&["code_store"]),
            Method::new("_inverse_code", _inverse_code),
            Method::new("_compute_sql_code", _compute_sql_code),
            Method::new("_compute_placeholder_code", _compute_placeholder_code)
                .depends_context(&["company"]).depends(&["code"]),
            Method::new("_search_placeholder_code", _search_placeholder_code),
            Method::new("_compute_sql_placeholder_code", _compute_sql_placeholder_code),
            Method::new("_compute_parent_ids", _compute_parent_ids).depends(&["parent_path"]),
            Method::new("_compute_field_path", _compute_field_path),
            Method::new("_compute_sql_field_path", _compute_sql_field_path),
            Method::new("_compute_account_root", _compute_account_root)
                .depends_context(&["company"]).depends(&["code"]),
            Method::new("_compute_sql_account_root", _compute_sql_account_root),
            Method::new("_search_account_root", _search_account_root),
            Method::new("_search_panel_domain_image", _search_panel_domain_image),
            Method::new("_compute_used", _compute_used),
            Method::new("_compute_sql_used", _compute_sql_used),
            Method::new("_search_new_account_code", _search_new_account_code).model(),
            Method::new("_compute_current_balance", _compute_current_balance)
                .depends_context(&["allowed_company_ids"]),
            Method::new("_compute_related_taxes_amount", _compute_related_taxes_amount)
                .depends_context(&["company"]),
            Method::new("_compute_sql_related_taxes_amount", _compute_sql_related_taxes_amount),
            Method::new("_compute_company_currency_id", _compute_company_currency_id)
                .depends_context(&["company"]),
            Method::new("_compute_sql_company_currency_id", _compute_sql_company_currency_id),
            Method::new("_compute_company_fiscal_country_code", _compute_company_fiscal_country_code)
                .depends_context(&["company"]),
            Method::new("_compute_opening_debit_credit", _compute_opening_debit_credit)
                .depends_context(&["company"]),
            Method::new("_compute_account_type", _compute_account_type),
            Method::new("_compute_account_tags", _compute_account_tags).depends(&["code"]),
            Method::new("_get_closest_parent_account", _get_closest_parent_account),
            Method::new("_compute_include_initial_balance", _compute_include_initial_balance)
                .depends(&["account_type"]),
            Method::new("_search_include_initial_balance", _search_include_initial_balance),
            Method::new("_get_internal_group", _get_internal_group),
            Method::new("_compute_internal_group", _compute_internal_group).depends(&["account_type"]),
            Method::new("_compute_sql_internal_group", _compute_sql_internal_group),
            Method::new("_search_internal_group", _search_internal_group),
            Method::new("_compute_reconcile", _compute_reconcile).depends(&["account_type"]),
            // opening debit/credit inverses
            Method::new("_set_opening_debit", _set_opening_debit),
            Method::new("_set_opening_credit", _set_opening_credit),
            Method::new("_set_opening_balance", _set_opening_balance),
            Method::new("_set_opening_debit_credit", _set_opening_debit_credit),
            Method::new("_load_precommit_update_opening_move", _load_precommit_update_opening_move).model(),
            // search / naming
            Method::new("default_get", default_get).model(),
            Method::new("_get_most_frequent_accounts_for_partner", _get_most_frequent_accounts_for_partner).model(),
            Method::new("_get_name_search_account_types", _get_name_search_account_types),
            Method::new("name_search", name_search).model().readonly(),
            Method::new("_search_display_name", _search_display_name).model(),
            Method::new("_onchange_account_type", _onchange_account_type).onchange(&["account_type"]),
            Method::new("_split_code_name", _split_code_name),
            Method::new("_onchange_name", _onchange_name).onchange(&["name"]),
            Method::new("_should_display_asset_tag", _should_display_asset_tag),
            Method::new("_onchange_code", _onchange_code).onchange(&["code"]),
            Method::new("_compute_display_name", _compute_display_name)
                .depends_context(&["company", "formatted_display_name", "from_bill"]).depends(&["code"]),
            Method::new("copy_data", copy_data),
            Method::new("_search", _search).model(),
            Method::new("name_create", name_create).model(),
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("load", load).model(),
            Method::new("_ensure_code_is_unique", _ensure_code_is_unique),
            Method::new("_create_default_journals", _create_default_journals),
            Method::new("_load_records_write", _load_records_write),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_except_contains_journal_items", _unlink_except_contains_journal_items).ondelete(false),
            Method::new("_unlink_except_linked_to_fiscal_position", _unlink_except_linked_to_fiscal_position)
                .ondelete(false),
            Method::new("_unlink_except_linked_to_tax_repartition_line", _unlink_except_linked_to_tax_repartition_line)
                .ondelete(false),
            // server actions
            Method::new("action_open_related_taxes", action_open_related_taxes),
            Method::new("action_validate_opening_move", action_validate_opening_move),
            Method::new("get_import_templates", get_import_templates).model(),
            // merge / unmerge (the `_action_unmerge` body is unit
            // account-mdl-account_account_2)
            Method::new("_merge_method", _merge_method),
            Method::new("action_unmerge", action_unmerge),
            Method::new("_check_action_unmerge_possible", _check_action_unmerge_possible),
            Method::new("_action_unmerge_get_user_confirmation", _action_unmerge_get_user_confirmation),
        ]
    }
}

/// The classes of this unit file, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountAccount)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::domains::Domain;
    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::ModelClass;
    use odoo_orm::registry::Registry;

    /// A registry holding only `account.account` (fields, no database).
    fn test_recs() -> Records {
        let mut registry = Registry::init("test_db_account_account", Vec::new());
        let mut class = ModelClass::new("account.account", AccountAccount.meta());
        for field in AccountAccount.fields() {
            class.fields.insert(field.name.clone(), field);
        }
        registry.set_model("account.account", Arc::new(class));
        let env = Environment::detached(Arc::new(registry));
        let class = env.registry().get_model("account.account").unwrap();
        Records::new(env, class, ())
    }

    /// An empty method chain, for calling the method functions directly.
    fn new_ctx() -> MethodCtx {
        MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0)
    }

    // The companies of the fixture user (`res.users._get_company_ids`).
    odoo_orm::method! {
        async fn user_company_ids(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx) -> OdooResult<Ret> {
            Ok(Ret::Value(v!([1])))
        }
    }

    #[test]
    fn test_defs_lists_account_account() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        let meta = defs[0].meta();
        // _name / _inherit / _description / _order / _parent_store / _check_company_auto
        assert_eq!(meta.name.as_deref(), Some("account.account"));
        assert_eq!(meta.inherit, vec!["mail.thread".to_string(), "mail.activity.mixin".to_string()]);
        assert_eq!(meta.description.as_deref(), Some("Account"));
        assert_eq!(meta.order.as_deref(), Some("code_path, account_type, name_path, id"));
        assert!(meta.parent_store);
        assert_eq!(meta.check_company_auto, Some(true));
        // `_check_company_domain = models.check_companies_domain_parent_of`
        let names: Vec<&str> = defs[0].methods().iter().map(|m| m.name).collect();
        assert!(names.contains(&"_check_company_domain"));
    }

    #[test]
    fn test_account_account_fields_match_the_python_order() {
        let fields = AccountAccount.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name", "description", "currency_id", "company_currency_id", "company_fiscal_country_code",
                "code", "code_store", "placeholder_code", "code_path", "name_path", "active", "used",
                "account_type", "include_initial_balance", "internal_group", "reconcile", "tax_ids", "note",
                "company_ids", "code_mapping_ids", "tag_ids", "root_id", "parent_id", "parent_path",
                "parent_ids", "opening_debit", "opening_credit", "opening_balance", "current_balance",
                "related_taxes_amount", "non_trade", "display_mapping_tab", "account_stock_variation_id",
                "account_stock_variation_active", "account_stock_expense_id", "account_stock_expense_active",
            ]
        );
        // the constant tables of the Python module
        assert_eq!(ACCOUNT_TYPES.len(), 20);
        assert_eq!(INTERNAL_GROUPS.len(), 6);
        assert_eq!(ACCOUNT_TYPE_TO_JOURNAL_TYPE.len(), 2);
        assert_eq!(account_type_to_journal_type("asset_cash"), Some("bank"));
        assert_eq!(account_type_to_journal_type("liability_credit_card"), Some("credit"));
        assert_eq!(account_type_to_journal_type("income"), None);
    }

    /// The `compute_sql` hooks resolve through the ORM (account_account.py:321,
    /// 349, 419, 451, 499, 613, 639, 735): every SQL-computed field carries its
    /// hook, and the field machinery hands the table out as a token to the
    /// registered methods. The tracked fields carry `tracking=True` too.
    #[tokio::test]
    async fn test_compute_sql_hooks_through_the_orm() {
        let fields = AccountAccount.fields();
        let named = |name: &str| match fields.iter().find(|field| field.name == name).unwrap().compute_sql.as_ref() {
            Some(ComputeSqlSpec::Name(hook)) => Some(*hook),
            Some(ComputeSqlSpec::Closure(_)) => Some("<closure>"),
            None => None,
        };
        for (name, hook) in [
            ("company_currency_id", "_compute_sql_company_currency_id"),
            ("code", "_compute_sql_code"),
            ("placeholder_code", "_compute_sql_placeholder_code"),
            ("used", "_compute_sql_used"),
            ("internal_group", "_compute_sql_internal_group"),
            ("root_id", "_compute_sql_account_root"),
            ("related_taxes_amount", "_compute_sql_related_taxes_amount"),
            // `compute_sql=lambda self, table: self._compute_sql_field_path(table, fname)`
            ("code_path", "<closure>"),
            ("name_path", "<closure>"),
        ] {
            assert_eq!(named(name), Some(hook), "{name}");
        }
        for name in ["name", "currency_id", "code", "active", "account_type", "reconcile", "note", "tag_ids"] {
            assert!(fields.iter().find(|field| field.name == name).unwrap().has_tracking(), "{name}");
        }

        let mut registry = Registry::init("test_db_account_account_sql", Vec::new());
        let mut class = ModelClass::new("account.account", AccountAccount.meta());
        for field in AccountAccount.fields() {
            class.fields.insert(field.name.clone(), field);
        }
        for method in AccountAccount.methods() {
            class.methods.insert(
                method.name.to_string(),
                Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![method])),
            );
        }
        registry.set_model("account.account", Arc::new(class));
        let recs = Environment::detached(Arc::new(registry)).model("account.account");
        let query = odoo_orm::query::Query::new(Some(&recs), None, None).unwrap();
        let table = query.table();
        let alias = table.alias();
        let (sql, params) = table.get_field_sql("internal_group").await.unwrap().sql_tuple();
        assert_eq!(sql, format!("split_part(\"{alias}\".\"account_type\", '_', 1)"));
        assert!(params.is_empty());
    }

    /// `_search_placeholder_code` (account_account.py:395): the placeholder
    /// code resolves through its hook on the search query, and the result
    /// `('id', 'in', query)` carries the query as a token; the other
    /// operators give `NotImplemented` (`None`).
    #[tokio::test]
    async fn test_search_placeholder_code() {
        let mut registry = Registry::init("test_db_account_account_search", Vec::new());
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".into(), FieldDef::id());
        users.methods.insert(
            "_get_company_ids".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_get_company_ids", user_company_ids)])),
        );
        registry.set_model("res.users", Arc::new(users));
        let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
        company.fields.insert("id".into(), FieldDef::id());
        let mut root_id = FieldDef::many2one("root_id", "res.company");
        root_id.setup_attrs("res.company", "root_id");
        company.fields.insert("root_id".into(), root_id);
        registry.set_model("res.company", Arc::new(company));
        let mut class = ModelClass::new("account.account", AccountAccount.meta());
        for field in AccountAccount.fields() {
            class.fields.insert(field.name.clone(), field);
        }
        for method in AccountAccount.methods() {
            class.methods.insert(
                method.name.to_string(),
                Arc::new(MethodChain::from_methods(vec![method])),
            );
        }
        registry.set_model("account.account", Arc::new(class));
        let env = Environment::detached_as(Arc::new(registry), 1, true);
        // the company has no parent company (its root is itself in a database)
        let company = env.model("res.company").browse(vec![1]);
        let root_field = company.class().get_field("root_id").unwrap().clone();
        env.cache().set(&company, &root_field, Value::Bool(false), false).await.unwrap();
        let mut context = Object::new();
        context.insert("allowed_company_ids".to_string(), v!([1]));
        let recs = env.model("account.account").with_context(context);

        async fn call(recs: &Records, operator: &str, value: Value) -> Ret {
            recs.call("_search_placeholder_code", &[v!(operator), value], &Object::new()).await.unwrap()
        }
        // the `(field, operator, value)` triple of the returned domain, in its legacy form
        fn triple(domain: &Domain) -> Vec<Value> {
            match domain.iter_legacy().first() {
                Some(Value::Array(items)) => items.clone(),
                other => panic!("a one-condition domain, got {other:?}"),
            }
        }
        fn query_of(domain: &Domain) -> odoo_orm::query::Query {
            odoo_orm::query::Query::from_token(&triple(domain)[2]).expect("the query of the search")
        }

        // Python: NotImplemented for the other operators
        assert!(matches!(call(&recs, "=", v!("x")).await, Ret::None));
        assert!(matches!(call(&recs, "ilike", v!("x")).await, Ret::None));

        // 'in': the query filters on the placeholder code SQL of the accounts
        let Ret::Value(domain) = call(&recs, "in", v!(["400000", "500000"])).await else {
            panic!("the search method returns a domain")
        };
        let domain = Domain::new_internal(&domain).unwrap();
        assert_eq!(triple(&domain)[..2], [v!("id"), v!("in")]);
        let query = query_of(&domain);
        let (sql, params) = query.where_clause().unwrap().sql_tuple();
        assert!(sql.contains(" IN "), "{sql}");
        // the placeholder code: the COALESCE over the first company of the account
        assert!(sql.contains("COALESCE("), "{sql}");
        assert!(sql.contains("account_first_company"), "{sql}");
        assert!(query.join_kind("account_first_company").unwrap().is_some());
        assert!(format!("{params:?}").contains("400000"), "{params:?}");
        assert!(format!("{params:?}").contains("500000"), "{params:?}");

        // '=ilike': the value is the pattern
        let Ret::Value(domain) = call(&recs, "=ilike", v!("40%")).await else {
            panic!("the search method returns a domain")
        };
        let domain = Domain::new_internal(&domain).unwrap();
        let query = query_of(&domain);
        let (sql, params) = query.where_clause().unwrap().sql_tuple();
        assert!(sql.contains(" ILIKE "), "{sql}");
        assert!(params.contains(&v!("40%")), "{params:?}");
    }

    #[tokio::test]
    async fn test_split_code_name() {
        // `_split_code_name` (account_account.py:915): the ACCOUNT_REGEX split
        let recs = test_recs();
        async fn call(recs: &Records, code_name: &str) -> (String, String) {
            let ret = _split_code_name(recs, &[v!(code_name)], &Object::new(), &mut new_ctx())
                .await
                .unwrap();
            let value = match ret {
                Ret::Value(value) => value,
                _ => panic!("expected a value"),
            };
            let items = value.as_slice().unwrap_or_default().to_vec();
            let code = match items.first() {
                Some(code) if code.is_truthy() => code.to_string(),
                _ => String::new(),
            };
            let name = items.get(1).map(Value::to_string).unwrap_or_default();
            (code, name)
        }
        // a code then a name
        assert_eq!(call(&recs, "400000 Sales").await, ("400000".to_string(), "Sales".to_string()));
        assert_eq!(
            call(&recs, "1021A Fixed Assets").await,
            ("1021A".to_string(), "Fixed Assets".to_string())
        );
        // no digits: the code part is None (falsy) and the name is the whole
        assert_eq!(call(&recs, "hello").await, (String::new(), "hello".to_string()));
        // no name: the name part is empty
        assert_eq!(call(&recs, "400000").await, ("400000".to_string(), String::new()));
        // empty input
        assert_eq!(call(&recs, "").await, (String::new(), String::new()));
        // the name is stripped
        assert_eq!(call(&recs, "600000   Travel ").await, ("600000".to_string(), "Travel".to_string()));
    }

    #[test]
    fn test_account_code_number_regex_groups() {
        // `(.*?)(\d*)(\D*?)$` groups of `_search_new_account_code`
        let groups = |code: &str| -> (String, String, String) {
            let caps = ACCOUNT_CODE_NUMBER_REGEX.captures(code).unwrap();
            (
                caps.get(1).map(|m| m.as_str().to_string()).unwrap_or_default(),
                caps.get(2).map(|m| m.as_str().to_string()).unwrap_or_default(),
                caps.get(3).map(|m| m.as_str().to_string()).unwrap_or_default(),
            )
        };
        assert_eq!(groups("102100"), ("".to_string(), "102100".to_string(), "".to_string()));
        assert_eq!(groups("1598"), ("".to_string(), "1598".to_string(), "".to_string()));
        assert_eq!(groups("10.01.08"), ("10.01.".to_string(), "08".to_string(), "".to_string()));
        assert_eq!(groups("1021A"), ("".to_string(), "1021".to_string(), "A".to_string()));
        // a code without digits: the empty prefix wins (leftmost-first), the
        // suffix takes the whole name — `_search_new_account_code` then falls
        // back on the `.copy` candidates
        assert_eq!(groups("hello"), ("".to_string(), "".to_string(), "hello".to_string()));
    }

    #[test]
    fn test_account_code_regex_matches() {
        // `_check_account_code` (account_account.py:290): the allowed shapes
        assert!(ACCOUNT_CODE_REGEX.is_match("400000"));
        assert!(ACCOUNT_CODE_REGEX.is_match("10.01.08"));
        assert!(ACCOUNT_CODE_REGEX.is_match("1021A"));
        assert!(ACCOUNT_CODE_REGEX.is_match("A-B.C"));
        assert!(!ACCOUNT_CODE_REGEX.is_match("400 000"));
        assert!(!ACCOUNT_CODE_REGEX.is_match("400/000"));
        assert!(!ACCOUNT_CODE_REGEX.is_match(""));
    }

    #[tokio::test]
    async fn test_get_internal_group_and_name_search_account_types() {
        let recs = test_recs();
        // `_get_internal_group` (account_account.py:716)
        async fn group(recs: &Records, account_type: &str) -> String {
            let ret = _get_internal_group(recs, &[v!(account_type)], &Object::new(), &mut new_ctx())
                .await
                .unwrap();
            match ret {
                Ret::Value(value) => value.to_string(),
                _ => panic!("expected a value"),
            }
        }
        assert_eq!(group(&recs, "asset_receivable").await, "asset");
        assert_eq!(group(&recs, "liability_credit_card").await, "liability");
        assert_eq!(group(&recs, "equity_unaffected").await, "equity");
        assert_eq!(group(&recs, "off_balance").await, "off");
        // `_get_name_search_account_types` (account_account.py:860)
        async fn types(recs: &Records, move_type: &str) -> Option<Vec<String>> {
            let ret = _get_name_search_account_types(recs, &[v!(move_type)], &Object::new(), &mut new_ctx())
                .await
                .unwrap();
            match ret {
                Ret::None | Ret::Value(Value::Null) => None,
                Ret::Value(value) => Some(
                    value
                        .as_slice()
                        .unwrap_or_default()
                        .iter()
                        .map(Value::to_string)
                        .collect(),
                ),
                _ => panic!("expected a value"),
            }
        }
        assert_eq!(types(&recs, "out_invoice").await, Some(vec!["income".to_string()]));
        assert_eq!(
            types(&recs, "in_invoice").await,
            Some(vec!["expense".to_string(), "asset_fixed".to_string(), "expense_direct_cost".to_string()])
        );
        assert_eq!(types(&recs, "out_refund").await, Some(vec!["income".to_string()]));
        assert_eq!(types(&recs, "entry").await, None);
    }

    #[tokio::test]
    async fn test_search_display_name_domains() {
        // `_search_display_name` (account_account.py:893)
        let recs = test_recs();
        async fn domain(recs: &Records, operator: &str, value: Value) -> Option<Vec<Value>> {
            let ret = _search_display_name(recs, &[v!(operator), value], &Object::new(), &mut new_ctx())
                .await
                .unwrap();
            match ret {
                Ret::Value(value) => Some(value.as_slice().unwrap_or_default().to_vec()),
                Ret::None => None, // Python: NotImplemented
                _ => panic!("expected a value"),
            }
        }
        // a string value with an ilike operator: the code prefix, the name
        // path field and the description — ['|', '|', A, B, C] in polish
        // notation
        let leaves = domain(&recs, "ilike", v!("400000 Sales")).await.expect("a domain");
        assert_eq!(leaves.len(), 5);
        assert_eq!(leaves[0], v!("|"));
        assert_eq!(leaves[1], v!("|"));
        let code_leaf = leaves[2].as_slice().unwrap();
        assert_eq!(code_leaf[0], v!("code"));
        assert_eq!(code_leaf[1], v!("=like"));
        assert_eq!(code_leaf[2], v!("400000%"));
        let name_leaf = leaves[3].as_slice().unwrap();
        assert_eq!(name_leaf[0], v!("name_path"));
        assert_eq!(name_leaf[1], v!("ilike"));
        assert_eq!(name_leaf[2], v!("400000 Sales"));
        let description_leaf = leaves[4].as_slice().unwrap();
        assert_eq!(description_leaf[0], v!("description"));
        // an `in` operator with a list of names: ['|', code in [...], name in [...]]
        let leaves = domain(&recs, "in", v!(["400000 Sales", "hello"])).await.expect("a domain");
        assert_eq!(leaves.len(), 3);
        let code_in_leaf = leaves[1].as_slice().unwrap();
        assert_eq!(code_in_leaf[0], v!("code"));
        assert_eq!(
            code_in_leaf[2],
            v!(["400000".to_string(), "hello".to_string()])
        );
        let name_in_leaf = leaves[2].as_slice().unwrap();
        assert_eq!(name_in_leaf[0], v!("name"));
        assert_eq!(name_in_leaf[2], v!(["400000 Sales".to_string(), "hello".to_string()]));
        // an unsupported operator: Python returns NotImplemented → the port
        // returns None (the machinery falls back / raises)
        assert!(domain(&recs, "not ilike", v!("x")).await.is_none());
        // a non-string, non-collection value: NotImplemented too
        assert!(domain(&recs, "ilike", v!(42)).await.is_none());
    }
}
