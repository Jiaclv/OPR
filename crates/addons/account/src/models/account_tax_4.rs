//! Port of `odoo/addons/account/models/account_tax.py` lines 3055-4539
//! (unit account-mdl-account_tax_4).
//!
//! The range is the tail of the `AccountTax` class: a pure extension of
//! `account.tax` carrying no new field — only the methods whose `def` lies in
//! those lines (the tax-lines generation, the advanced lines manipulation
//! helpers, the global-discount / down-payment preparation, the dispatching of
//! lines and the EDI helpers). The defining part of `account.tax` is ported by
//! unit account-mdl-account_tax_2 (`account_tax_2.rs`); the other methods of
//! the class belong to the units account-mdl-account_tax_2/_3/_5.
//!
//! The base lines / tax data these helpers exchange are Python dicts; the port
//! carries them as `Value`s with the shapes the dynamic-call convention gives
//! them (see [`util`]):
//! - a recordset inside a dict is its id(s) in the RPC shape of a field read:
//!   a singleton recordset is `Value::Int` (or `Value::Bool(false)` when
//!   empty), an x2many recordset a list of ids;
//! - a Python dict used as a mapping key (`frozendict`, a recordset) is its
//!   canonical JSON text;
//! - the Python callables the helpers take cannot travel through the
//!   dynamic-call convention: the registered methods only accept `None`, a
//!   truthy value hits the `todo!` seam;
//! - the Python methods that mutate the base lines in place and return `None`
//!   return the mutated list instead (the port's mutator convention).
//!
//! Submodules, by theme (the Python order is kept inside each of them):
//! - [`util`]: the shared dynamic-call and dict helpers;
//! - [`tax_lines`]: the tax totals post-processing and the tax lines
//!   generation, L3055-3190;
//! - [`helpers`]: `_can_be_discounted`, `_merge_tax_details` and the manual
//!   tax amounts, L3196-3301;
//! - [`split`]: the splitting of tax data / tax details / base lines,
//!   L3303-3466;
//! - [`reduce`]: the base lines reduction and partition, L3468-3857;
//! - [`discount`]: the global discount and down payment preparation,
//!   L3863-3966;
//! - [`dispatch`]: the dispatching of lines, L3972-4375;
//! - [`edi`]: the EDI helpers, L4381-4539.

// The submodules carry explicit `#[path]` attributes: the unit crate includes
// this file through a `#[path]` on `mod account_tax_4`, which makes implicit
// submodule resolution look next to the including file instead of next to this
// one. With the explicit paths both the unit crate and the real crate
// (`src/models.rs` doing a plain `pub mod account_tax_4;`) resolve the same
// files.
#[path = "account_tax_4/util.rs"]
pub mod util;
#[path = "account_tax_4/tax_lines.rs"]
pub mod tax_lines;
#[path = "account_tax_4/helpers.rs"]
pub mod helpers;
#[path = "account_tax_4/split.rs"]
pub mod split;
#[path = "account_tax_4/reduce.rs"]
pub mod reduce;
#[path = "account_tax_4/discount.rs"]
pub mod discount;
#[path = "account_tax_4/dispatch.rs"]
pub mod dispatch;
#[path = "account_tax_4/edi.rs"]
pub mod edi;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

/// The methods of `AccountTax` whose `def` lies in lines 3055-4539 of
/// `account_tax.py`, registered as a pure `_inherit = 'account.tax'`
/// extension.
pub struct AccountTaxPart4;

impl ModelDef for AccountTaxPart4 {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // a pure extension: no `_name`, only the `_inherit`
        ModelMeta::extending(&["account.tax"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the range declares no field of its own
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // POST-PROCESSING / TAX LINES GENERATION (account_tax.py:3055-3190)
            Method::new("_exclude_tax_groups_from_tax_totals_summary", tax_lines::_exclude_tax_groups_from_tax_totals_summary).model(),
            Method::new("_prepare_tax_lines", tax_lines::_prepare_tax_lines).model(),
            // ADVANCED LINES MANIPULATION HELPERS (account_tax.py:3196-3301)
            Method::new("_can_be_discounted", helpers::_can_be_discounted),
            Method::new("_merge_tax_details", helpers::_merge_tax_details).model(),
            Method::new("_fix_base_lines_tax_details_on_manual_tax_amounts", helpers::_fix_base_lines_tax_details_on_manual_tax_amounts).model(),
            // SPLITTING (account_tax.py:3303-3466)
            Method::new("_split_tax_data", split::_split_tax_data).model(),
            Method::new("_split_tax_details", split::_split_tax_details).model(),
            Method::new("_split_base_line", split::_split_base_line).model(),
            // BASE LINES REDUCTION (account_tax.py:3468-3857)
            Method::new("_reduce_base_lines_with_grouping_function", reduce::_reduce_base_lines_with_grouping_function).model(),
            Method::new("_reduce_base_lines_to_target_amount", reduce::_reduce_base_lines_to_target_amount).model(),
            Method::new("_partition_base_lines_taxes", reduce::_partition_base_lines_taxes).model(),
            Method::new("_prepare_discountable_base_lines", reduce::_prepare_discountable_base_lines).model(),
            // GLOBAL DISCOUNT / DOWN PAYMENT (account_tax.py:3863-3966)
            Method::new("_prepare_global_discount_lines", discount::_prepare_global_discount_lines).model(),
            Method::new("_prepare_base_lines_for_down_payment", discount::_prepare_base_lines_for_down_payment).model(),
            Method::new("_prepare_down_payment_lines", discount::_prepare_down_payment_lines).model(),
            // DISPATCHING OF LINES (account_tax.py:3972-4375)
            Method::new("_dispatch_taxes_into_new_base_lines", dispatch::_dispatch_taxes_into_new_base_lines).model(),
            Method::new("_turn_removed_taxes_into_new_base_lines", dispatch::_turn_removed_taxes_into_new_base_lines).model(),
            Method::new("_dispatch_global_discount_lines", dispatch::_dispatch_global_discount_lines).model(),
            Method::new("_squash_global_discount_lines", dispatch::_squash_global_discount_lines).model(),
            Method::new("_dispatch_return_of_merchandise_lines", dispatch::_dispatch_return_of_merchandise_lines).model(),
            Method::new("_squash_return_of_merchandise_lines", dispatch::_squash_return_of_merchandise_lines).model(),
            // EDI HELPERS (account_tax.py:4381-4539)
            Method::new("_get_delta_amount_to_reach_target", edi::_get_delta_amount_to_reach_target).model(),
            Method::new("_round_raw_total_excluded", edi::_round_raw_total_excluded).model(),
            Method::new("_get_gross_total_without_tax", edi::_get_gross_total_without_tax).model(),
        ]
    }
}

/// The model classes of this unit file, in the order of the Python file: the
/// range only extends `account.tax` (the class itself is defined by unit
/// account-mdl-account_tax_2).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountTaxPart4)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::HashMap;
    use std::future::Future;
    use std::pin::Pin;

    use odoo::sql_db::Cursor;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::SelectionSpec;
    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    // -- the fixture registry ------------------------------------------------

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// Install the given methods over the base method chains, most-derived
    /// first, like the registry composition does.
    fn install(mut class: ModelClass, methods: Vec<Method>) -> ModelClass {
        let mut grouped: HashMap<String, Vec<Method>> = HashMap::new();
        for method in methods {
            grouped.entry(method.name.to_string()).or_default().push(method);
        }
        for method in odoo_orm::models::base_model_methods() {
            grouped.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, list) in grouped {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(list)));
        }
        class
    }

    /// A minimal class with the given fields (set up), for the comodels the
    /// methods touch.
    fn stub_class(name: &str, fields: Vec<FieldDef>, methods: Vec<Method>) -> ModelClass {
        let mut class = ModelClass::new(name, ModelMeta::new(name));
        for field in fields {
            class.fields.insert(field.name.clone(), defined(name, field));
        }
        class.fields.insert("id".to_string(), defined(name, FieldDef::id()));
        install(class, methods)
    }

    /// The unit's `account.tax` class, with its fixture fields set up, its
    /// methods installed over the base ones, and the test stubs of the
    /// not-yet-ported units (`account_tax.py:1836` `_normalize_target_factors`,
    /// `:1873` `_distribute_delta_amount_smoothly`, `:1596`
    /// `_prepare_base_line_for_taxes_computation`, `:2385`
    /// `_prepare_tax_line_repartition_grouping_key`, `:905`
    /// `_is_price_included`) standing in for unit account_tax_3/_2.
    fn tax_class() -> ModelClass {
        let amount_type_pairs: Vec<(String, String)> = [
            ("fixed", "Fixed"),
            ("code", "Python Code"),
            ("percent", "Percentage of Price"),
            ("division", "Percentage of Price Tax Included"),
        ]
        .iter()
        .map(|(v, l)| (v.to_string(), l.to_string()))
        .collect();
        let mut class = ModelClass::new("account.tax", ModelMeta::new("account.tax"));
        let fields = vec![
            FieldDef::char("name"),
            FieldDef::selection("amount_type", SelectionSpec::Static(amount_type_pairs)),
            FieldDef::boolean("price_include"),
        ];
        for field in fields {
            class.fields.insert(field.name.clone(), defined("account.tax", field));
        }
        class.fields.insert("id".to_string(), defined("account.tax", FieldDef::id()));
        let methods: Vec<Method> = AccountTaxPart4.methods().into_iter().chain(test_stubs()).collect();
        install(class, methods)
    }

    /// A registry with `account.tax` and the stubs its methods touch
    /// (`res.company` with its currency, `res.currency` with the
    /// `round`/`is_zero` fixture of unit base-res-currency), on a null-cursor
    /// superuser environment.
    fn test_env(context: Object) -> Environment {
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("account.tax", Arc::new(tax_class()));
        registry.set_model(
            "res.company",
            Arc::new(stub_class(
                "res.company",
                vec![FieldDef::many2one("currency_id", "res.currency")],
                Vec::new(),
            )),
        );
        registry.set_model(
            "res.currency",
            Arc::new(stub_class(
                "res.currency",
                vec![FieldDef::float("rounding"), FieldDef::integer("decimal_places")],
                currency_stubs(),
            )),
        );
        Environment::new(
            Cursor::null("test_db"),
            odoo::init::SUPERUSER_ID,
            context,
            true,
            Arc::new(registry),
        )
        .expect("environment")
    }

    /// A singleton `account.tax` recordset with the given cached values.
    async fn tax_of(env: &Environment, id: i64, values: Object) -> Records {
        let recs = env.model("account.tax").browse(vec![Id::Db(id)]);
        recs.update_cache(values, false).await.expect("seed the tax cache");
        recs
    }

    /// The fixture currency 1 (rounding 0.01, 2 decimal places) and company 1
    /// using it, seeded in the caches.
    async fn seed_currency_and_company(env: &Environment) {
        let currency = env.model("res.currency").browse(vec![Id::Db(1)]);
        currency
            .update_cache(vals! {"rounding": 0.01, "decimal_places": 2}, false)
            .await
            .expect("seed the currency cache");
        let company = env.model("res.company").browse(vec![Id::Db(1)]);
        company
            .update_cache(vals! {"currency_id": v!(1)}, false)
            .await
            .expect("seed the company cache");
    }

    // -- structural tests ----------------------------------------------------

    /// The meta attributes of the extension (account_tax.py:55-56).
    #[test]
    fn test_meta_is_a_pure_extension() {
        let def = AccountTaxPart4;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["account.tax".to_string()]);
    }

    /// Lines 3055-4539 declare only methods.
    #[test]
    fn test_no_fields_in_the_range() {
        assert!(AccountTaxPart4.fields().is_empty());
    }

    /// The methods, in the order of the Python file, without duplicates.
    #[test]
    fn test_methods_are_all_registered_in_python_order() {
        let names: Vec<&str> = AccountTaxPart4.methods().iter().map(|m| m.name).collect();
        assert_eq!(names.len(), 24);
        assert_eq!(
            &names[..8],
            &[
                "_exclude_tax_groups_from_tax_totals_summary",
                "_prepare_tax_lines",
                "_can_be_discounted",
                "_merge_tax_details",
                "_fix_base_lines_tax_details_on_manual_tax_amounts",
                "_split_tax_data",
                "_split_tax_details",
                "_split_base_line",
            ]
        );
        assert_eq!(names[8], "_reduce_base_lines_with_grouping_function");
        assert_eq!(names[9], "_reduce_base_lines_to_target_amount");
        assert_eq!(names[15], "_dispatch_taxes_into_new_base_lines");
        assert_eq!(names[19], "_dispatch_return_of_merchandise_lines");
        assert_eq!(names[21], "_get_delta_amount_to_reach_target");
        assert_eq!(names[23], "_get_gross_total_without_tax");
        // every name is unique (a duplicated registration is a porting bug)
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len());
    }

    /// The `@api.model` decorations: every method of the range is
    /// `@api.model` but `_can_be_discounted` (account_tax.py:3196).
    #[test]
    fn test_api_model_decorations() {
        let methods = AccountTaxPart4.methods();
        for method in &methods {
            let is_model = method.flags.model;
            if method.name == "_can_be_discounted" {
                assert!(!is_model, "_can_be_discounted is an instance method");
            } else {
                assert!(is_model, "{} must be @api.model", method.name);
            }
        }
    }

    /// `defs()` lists the extension.
    #[test]
    fn test_defs_lists_the_extension() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].meta().inherit, vec!["account.tax".to_string()]);
        assert_eq!(defs[0].module(), "account");
    }

    // -- `_can_be_discounted` (account_tax.py:3196) ---------------------------

    #[tokio::test]
    async fn test_can_be_discounted() {
        let env = test_env(Object::new());
        // amount_type not in ('fixed', 'code')
        for (amount_type, expected) in [("fixed", false), ("code", false), ("percent", true), ("division", true)] {
            let tax = tax_of(&env, 1, vals! {"amount_type": amount_type}).await;
            let ret = tax.call("_can_be_discounted", &[], &Object::new()).await.expect("_can_be_discounted");
            assert!(matches!(ret, Ret::Value(ref value) if value.is_truthy() == expected), "{amount_type}");
        }
    }

    // -- `_exclude_tax_groups_from_tax_totals_summary` (account_tax.py:3055) -

    /// A tax totals summary with one subtotal carrying two tax groups; the
    /// excluded one is wrapped into the base amounts, an empty subtotal is
    /// dropped.
    #[tokio::test]
    async fn test_exclude_tax_groups_from_tax_totals_summary() {
        let env = test_env(Object::new());
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        let tax_totals = Value::Object(vals! {
            "base_amount_currency": 100.0,
            "base_amount": 90.0,
            "tax_amount_currency": 21.0,
            "tax_amount": 18.9,
            "subtotals": v!([vals! {
                "base_amount_currency": 100.0,
                "base_amount": 90.0,
                "tax_amount_currency": 21.0,
                "tax_amount": 18.9,
                "tax_groups": v!([
                    vals! {"id": 7, "tax_amount_currency": 8.0, "tax_amount": 7.2},
                    vals! {"id": 9, "tax_amount_currency": 13.0, "tax_amount": 11.7},
                ]),
            }]),
        });
        let ret = recs
            .call("_exclude_tax_groups_from_tax_totals_summary", &[tax_totals.clone(), v!([7])], &Object::new())
            .await
            .expect("_exclude_tax_groups_from_tax_totals_summary");
        let Ret::Value(result) = ret else { panic!("expected a value") };
        // the subtotal keeps the group 9 only, and takes the amounts of the
        // excluded group 7
        let subtotals = util::value_list(result.get("subtotals").expect("subtotals")).unwrap();
        assert_eq!(subtotals.len(), 1);
        let subtotal = subtotals[0].clone();
        assert_eq!(util::req_float(util::as_obj(&subtotal).unwrap(), "base_amount_currency").unwrap(), 108.0);
        assert_eq!(util::req_float(util::as_obj(&subtotal).unwrap(), "base_amount").unwrap(), 97.2);
        assert_eq!(util::req_float(util::as_obj(&subtotal).unwrap(), "tax_amount_currency").unwrap(), 13.0);
        assert_eq!(util::req_float(util::as_obj(&subtotal).unwrap(), "tax_amount").unwrap(), 11.7);
        let tax_groups = util::req_list(util::as_obj(&subtotal).unwrap(), "tax_groups").unwrap();
        assert_eq!(tax_groups.len(), 1);
        assert_eq!(util::req(util::as_obj(&tax_groups[0]).unwrap(), "id").unwrap(), v!(9));
        // the summary takes the amounts of the excluded group too
        assert_eq!(util::req_float(util::as_obj(&result).unwrap(), "base_amount_currency").unwrap(), 108.0);
        assert_eq!(util::req_float(util::as_obj(&result).unwrap(), "tax_amount_currency").unwrap(), 13.0);
        // the original dict is left untouched (copy.deepcopy)
        let recs2 = env.model("account.tax").browse(vec![Id::Db(1)]);
        let ret2 = recs2
            .call("_exclude_tax_groups_from_tax_totals_summary", &[tax_totals.clone(), v!([])], &Object::new())
            .await
            .expect("no exclusion");
        let Ret::Value(result2) = ret2 else { panic!("expected a value") };
        assert_eq!(util::req_float(util::as_obj(&result2).unwrap(), "base_amount_currency").unwrap(), 100.0);
        // excluding both groups drops the whole subtotal
        let ret3 = recs2
            .call("_exclude_tax_groups_from_tax_totals_summary", &[tax_totals, v!([7, 9])], &Object::new())
            .await
            .expect("both groups");
        let Ret::Value(result3) = ret3 else { panic!("expected a value") };
        let subtotals3 = util::value_list(result3.get("subtotals").expect("subtotals")).unwrap();
        assert!(subtotals3.is_empty());
    }

    // -- `_merge_tax_details` (account_tax.py:3207) ---------------------------

    /// A tax details dict with the ten numeric fields of the Python shape.
    fn tax_details_of(taxes_data: Vec<Value>) -> Value {
        Value::Object(vals! {
            "raw_total_excluded_currency": 10.0,
            "raw_total_excluded": 9.0,
            "raw_total_included_currency": 12.1,
            "raw_total_included": 10.89,
            "total_excluded_currency": 10.0,
            "total_excluded": 9.0,
            "total_included_currency": 12.1,
            "total_included": 10.89,
            "delta_total_excluded_currency": 0.0,
            "delta_total_excluded": 0.0,
            "taxes_data": Value::from_vec(taxes_data),
        })
    }

    #[tokio::test]
    async fn test_merge_tax_details_sums_and_aggregates() {
        let env = test_env(Object::new());
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        let tax_data_1 = vals! {
            "tax": v!(1),
            "base_amount": 10.0, "base_amount_currency": 10.0,
            "tax_amount": 2.1, "tax_amount_currency": 2.1,
            "raw_base_amount": 10.0, "raw_base_amount_currency": 10.0,
            "raw_tax_amount": 2.1, "raw_tax_amount_currency": 2.1,
        };
        let tax_data_2 = vals! {
            "tax": v!(1),
            "base_amount": 5.0, "base_amount_currency": 5.0,
            "tax_amount": 1.05, "tax_amount_currency": 1.05,
            "raw_base_amount": 5.0, "raw_base_amount_currency": 5.0,
            "raw_tax_amount": 1.05, "raw_tax_amount_currency": 1.05,
        };
        let tax_data_3 = vals! {
            "tax": v!(2),
            "base_amount": 7.0, "base_amount_currency": 7.0,
            "tax_amount": 0.7, "tax_amount_currency": 0.7,
            "raw_base_amount": 7.0, "raw_base_amount_currency": 7.0,
            "raw_tax_amount": 0.7, "raw_tax_amount_currency": 0.7,
        };
        let details_1 = tax_details_of(vec![Value::Object(tax_data_1)]);
        let details_2 = tax_details_of(vec![Value::Object(tax_data_2), Value::Object(tax_data_3)]);
        let merged = helpers::merge_tax_details(&recs, &details_1, &details_2).await.expect("merge");
        // the totals are summed (Python's own float sums carry the same
        // IEEE-754 rounding, the assertions compare with a tolerance)
        assert_eq!(util::req_float(&merged, "total_excluded_currency").unwrap(), 20.0);
        assert!((util::req_float(&merged, "raw_total_included").unwrap() - 21.78).abs() < 1e-9);
        // the tax 1 data is aggregated
        let taxes_data = util::req_list(&merged, "taxes_data").unwrap();
        assert_eq!(taxes_data.len(), 2);
        let first = util::as_obj(&taxes_data[0]).unwrap();
        assert_eq!(util::req(first, "tax").unwrap(), v!(1));
        assert!((util::req_float(first, "tax_amount").unwrap() - 3.15).abs() < 1e-9);
        assert_eq!(util::req_float(first, "raw_base_amount_currency").unwrap(), 15.0);
        let second = util::as_obj(&taxes_data[1]).unwrap();
        assert_eq!(util::req(second, "tax").unwrap(), v!(2));
        assert!((util::req_float(second, "tax_amount").unwrap() - 0.7).abs() < 1e-9);
    }

    #[tokio::test]
    async fn test_merge_tax_details_shifts_the_base_of_missing_taxes() {
        let env = test_env(Object::new());
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        // a fixed tax present in details_1 only: its base is shifted by the
        // total excluded of details_2
        let tax_data = vals! {
            "tax": v!(3),
            "base_amount": 1.0, "base_amount_currency": 1.0,
            "tax_amount": 1.0, "tax_amount_currency": 1.0,
            "raw_base_amount": 1.0, "raw_base_amount_currency": 1.0,
            "raw_tax_amount": 1.0, "raw_tax_amount_currency": 1.0,
        };
        let details_1 = tax_details_of(vec![Value::Object(tax_data)]);
        let details_2 = tax_details_of(Vec::new());
        let merged = helpers::merge_tax_details(&recs, &details_1, &details_2).await.expect("merge");
        let taxes_data = util::req_list(&merged, "taxes_data").unwrap();
        assert_eq!(taxes_data.len(), 1);
        let td = util::as_obj(&taxes_data[0]).unwrap();
        // base_amount += tax_details_2['total_excluded'] ; raw_base_amount_currency += 10.0
        assert_eq!(util::req_float(td, "base_amount").unwrap(), 10.0);
        assert_eq!(util::req_float(td, "raw_base_amount_currency").unwrap(), 11.0);
        assert_eq!(util::req_float(td, "base_amount_currency").unwrap(), 11.0);
        assert_eq!(util::req_float(td, "raw_base_amount").unwrap(), 10.0);
    }

    // -- `_fix_base_lines_tax_details_on_manual_tax_amounts` (account_tax.py:3261)

    #[tokio::test]
    async fn test_fix_base_lines_tax_details_on_manual_tax_amounts() {
        let env = test_env(Object::new());
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        let tax_data_normal = vals! {
            "tax": v!(1),
            "is_reverse_charge": false,
            "tax_amount_currency": 2.1, "tax_amount": 1.89,
            "base_amount_currency": 10.0, "base_amount": 9.0,
        };
        let tax_data_reverse = vals! {
            "tax": v!(2),
            "is_reverse_charge": true,
            "tax_amount_currency": 3.0, "tax_amount": 2.7,
            "base_amount_currency": 5.0, "base_amount": 4.5,
        };
        let base_line = Value::Object(vals! {
            "tax_details": Value::Object(vals! {
                "total_excluded_currency": 10.0,
                "delta_total_excluded_currency": 0.5,
                "total_excluded": 9.0,
                "delta_total_excluded": 0.45,
                "taxes_data": v!([Value::Object(tax_data_normal), Value::Object(tax_data_reverse)]),
            }),
        });
        let mut base_lines = vec![base_line.clone()];
        helpers::fix_base_lines_tax_details_on_manual_tax_amounts(&mut base_lines, None)
            .await
            .expect("fix");
        let fixed = util::as_obj(&base_lines[0]).unwrap();
        assert_eq!(util::req_float(fixed, "manual_total_excluded_currency").unwrap(), 10.5);
        assert_eq!(util::req_float(fixed, "manual_total_excluded").unwrap(), 9.45);
        let manual_value = util::req(fixed, "manual_tax_amounts").unwrap();
        let manual = util::as_obj(&manual_value).unwrap();
        // the reverse charge tax is skipped; str(tax.id) is the key
        assert_eq!(manual.len(), 1);
        let amounts_value = util::req(manual, "1").unwrap();
        let amounts = util::as_obj(&amounts_value).unwrap();
        assert_eq!(util::req_float(amounts, "tax_amount_currency").unwrap(), 2.1);
        assert_eq!(util::req_float(amounts, "tax_amount").unwrap(), 1.89);
        assert_eq!(util::req_float(amounts, "base_amount_currency").unwrap(), 10.0);
        assert_eq!(util::req_float(amounts, "base_amount").unwrap(), 9.0);
        let _ = recs;
    }

    // -- `_prepare_tax_lines` (account_tax.py:3096) ---------------------------

    #[tokio::test]
    async fn test_prepare_tax_lines() {
        let env = test_env(Object::new());
        seed_currency_and_company(&env).await;
        tax_of(&env, 1, vals! {"name": "Tax 1"}).await;
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        let base_line = Value::Object(vals! {
            "sign": 1.0,
            "tax_tag_ids": v!([11, 12]),
            "tax_details": Value::Object(vals! {
                "total_excluded_currency": 100.0,
                "delta_total_excluded_currency": 0.0,
                "total_excluded": 90.0,
                "delta_total_excluded": 0.0,
                "taxes_data": v!([vals! {
                    "tax": v!(1),
                    "base_amount": 100.0,
                    "tax_reps_data": v!([vals! {
                        "grouping_key": vals! {"currency_id": v!(1), "__keep_zero_line": false, "account_id": v!(7)},
                        "tax_amount_currency": 21.0,
                        "tax_amount": 18.9,
                    }]),
                }]),
            }),
        });
        let ret = recs
            .call("_prepare_tax_lines", &[Value::from_vec(vec![base_line.clone()]), v!(1)], &Object::new())
            .await
            .expect("_prepare_tax_lines");
        let Ret::Value(result) = ret else { panic!("expected a value") };
        let result = util::as_obj(&result).unwrap();

        // base_lines_to_update: the tags command, the excluded amounts
        let base_lines_to_update = util::value_list(result.get("base_lines_to_update").unwrap()).unwrap();
        assert_eq!(base_lines_to_update.len(), 1);
        let Value::Tuple(entry) = &base_lines_to_update[0] else { panic!("expected a tuple") };
        assert_eq!(entry[0], base_line);
        let amounts = util::as_obj(&entry[1]).unwrap();
        assert_eq!(
            util::req(amounts, "tax_tag_ids").unwrap(),
            Value::Tuple(vec![v!(6), v!(0), v!([11, 12])]),
        );
        assert_eq!(util::req_float(amounts, "amount_currency").unwrap(), 100.0);
        assert_eq!(util::req_float(amounts, "balance").unwrap(), 90.0);

        // tax_lines_to_add: the stripped grouping key + the amounts
        let tax_lines_to_add = util::value_list(result.get("tax_lines_to_add").unwrap()).unwrap();
        assert_eq!(tax_lines_to_add.len(), 1);
        let to_add = util::as_obj(&tax_lines_to_add[0]).unwrap();
        assert_eq!(util::req(to_add, "currency_id").unwrap(), v!(1));
        assert_eq!(util::req(to_add, "account_id").unwrap(), v!(7));
        assert!(to_add.get("__keep_zero_line").is_none());
        // 'name': base_line.get('manual_tax_line_name', tax.name) — no manual
        // name here, the name of the tax record
        assert_eq!(util::req(to_add, "name").unwrap(), v!("Tax 1"));
        assert_eq!(util::req_float(to_add, "tax_base_amount").unwrap(), 100.0);
        assert_eq!(util::req_float(to_add, "amount_currency").unwrap(), 21.0);
        assert_eq!(util::req_float(to_add, "balance").unwrap(), 18.9);

        // no tax_lines given: nothing to update or delete
        assert!(util::value_list(result.get("tax_lines_to_delete").unwrap()).unwrap().is_empty());
        assert!(util::value_list(result.get("tax_lines_to_update").unwrap()).unwrap().is_empty());
    }

    /// A tax line whose grouping key matches is updated, the others deleted.
    #[tokio::test]
    async fn test_prepare_tax_lines_updates_and_deletes() {
        let env = test_env(Object::new());
        seed_currency_and_company(&env).await;
        tax_of(&env, 1, vals! {"name": "Tax 1"}).await;
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        let grouping_key = vals! {"currency_id": v!(1), "__keep_zero_line": false, "account_id": v!(7)};
        let base_line = Value::Object(vals! {
            "sign": 1.0,
            "tax_tag_ids": v!([]),
            "tax_details": Value::Object(vals! {
                "total_excluded_currency": 100.0,
                "delta_total_excluded_currency": 0.0,
                "total_excluded": 90.0,
                "delta_total_excluded": 0.0,
                "taxes_data": v!([vals! {
                    "tax": v!(1),
                    "base_amount": 100.0,
                    "tax_reps_data": v!([vals! {
                        "grouping_key": grouping_key.clone(),
                        "tax_amount_currency": 21.0,
                        "tax_amount": 18.9,
                    }]),
                }]),
            }),
        });
        // the tax line matching the grouping key (the stub of
        // _prepare_tax_line_repartition_grouping_key returns its 'grouping_key')
        let matching_tax_line = vals! {"grouping_key": grouping_key.clone(), "id": v!(55)};
        let other_tax_line = vals! {"grouping_key": vals! {"currency_id": v!(1), "__keep_zero_line": false, "account_id": v!(9)}, "id": v!(56)};
        let ret = recs
            .call(
                "_prepare_tax_lines",
                &[
                    Value::from_vec(vec![base_line]),
                    v!(1),
                    Value::from_vec(vec![Value::Object(matching_tax_line), Value::Object(other_tax_line)]),
                ],
                &Object::new(),
            )
            .await
            .expect("_prepare_tax_lines");
        let Ret::Value(result) = ret else { panic!("expected a value") };
        let result = util::as_obj(&result).unwrap();
        let to_update = util::value_list(result.get("tax_lines_to_update").unwrap()).unwrap();
        assert_eq!(to_update.len(), 1);
        let Value::Tuple(entry) = &to_update[0] else { panic!("expected a tuple") };
        assert_eq!(util::req(util::as_obj(&entry[0]).unwrap(), "id").unwrap(), v!(55));
        let to_delete = util::value_list(result.get("tax_lines_to_delete").unwrap()).unwrap();
        assert_eq!(to_delete.len(), 1);
        assert_eq!(util::req(util::as_obj(&to_delete[0]).unwrap(), "id").unwrap(), v!(56));
        // the matching key was consumed: nothing left to add
        assert!(util::value_list(result.get("tax_lines_to_add").unwrap()).unwrap().is_empty());
    }

    // -- `_split_tax_data` / `_split_tax_details` (account_tax.py:3303/:3359) -

    #[tokio::test]
    async fn test_split_tax_data_conserves_the_amounts() {
        let env = test_env(Object::new());
        seed_currency_and_company(&env).await;
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        let base_line = Value::Object(vals! {"currency_id": v!(1)});
        let tax_data = vals! {
            "tax": v!(1),
            "raw_tax_amount_currency": 30.0, "raw_tax_amount": 27.0,
            "raw_base_amount_currency": 100.0, "raw_base_amount": 90.0,
            "tax_amount_currency": 30.0, "tax_amount": 27.0,
            "base_amount_currency": 100.0, "base_amount": 90.0,
        };
        let target_factors = v!([vals! {"factor": 0.25}, vals! {"factor": 0.75}]);
        let split = split::split_tax_data(&recs, &base_line, &Value::Object(tax_data), &v!(1), &target_factors)
            .await
            .expect("split");
        assert_eq!(split.len(), 2);
        // the raw amounts are scaled by the factors
        assert_eq!(util::req_float(util::as_obj(&split[0]).unwrap(), "raw_tax_amount_currency").unwrap(), 7.5);
        assert_eq!(util::req_float(util::as_obj(&split[1]).unwrap(), "raw_tax_amount").unwrap(), 20.25);
        // no amount is lost or gained on the rounded amounts
        let tax_sum: f64 = split
            .iter()
            .map(|td| util::req_float(util::as_obj(td).unwrap(), "tax_amount_currency"))
            .sum::<OdooResult<f64>>()
            .unwrap();
        assert!((tax_sum - 30.0).abs() < 1e-9, "tax_amount_currency conserved: {tax_sum}");
        let base_sum: f64 = split
            .iter()
            .map(|td| util::req_float(util::as_obj(td).unwrap(), "base_amount"))
            .sum::<OdooResult<f64>>()
            .unwrap();
        assert!((base_sum - 90.0).abs() < 1e-9, "base_amount conserved: {base_sum}");
    }

    #[tokio::test]
    async fn test_split_tax_details_conserves_the_totals() {
        let env = test_env(Object::new());
        seed_currency_and_company(&env).await;
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        let base_line = Value::Object(vals! {
            "currency_id": v!(1),
            "tax_details": Value::Object(vals! {
                "raw_total_excluded_currency": 100.0, "raw_total_excluded": 90.0,
                "raw_total_included_currency": 121.0, "raw_total_included": 108.9,
                "total_excluded_currency": 100.0, "total_excluded": 90.0,
                "taxes_data": v!([vals! {
                    "tax": v!(1),
                    "raw_tax_amount_currency": 21.0, "raw_tax_amount": 18.9,
                    "raw_base_amount_currency": 100.0, "raw_base_amount": 90.0,
                    "tax_amount_currency": 21.0, "tax_amount": 18.9,
                    "base_amount_currency": 100.0, "base_amount": 90.0,
                }]),
            }),
        });
        let target_factors = v!([vals! {"factor": 0.4}, vals! {"factor": 0.3}, vals! {"factor": 0.3}]);
        let split = split::split_tax_details(&recs, &base_line, &v!(1), &target_factors)
            .await
            .expect("split");
        assert_eq!(split.len(), 3);
        // the raw totals are scaled by the normalized factors
        assert_eq!(util::req_float(util::as_obj(&split[0]).unwrap(), "raw_total_excluded_currency").unwrap(), 40.0);
        assert_eq!(util::req_float(util::as_obj(&split[2]).unwrap(), "raw_total_excluded").unwrap(), 27.0);
        // no amount is lost or gained
        let excluded_sum: f64 = split
            .iter()
            .map(|td| util::req_float(util::as_obj(td).unwrap(), "total_excluded_currency"))
            .sum::<OdooResult<f64>>()
            .unwrap();
        assert!((excluded_sum - 100.0).abs() < 1e-9, "total_excluded_currency conserved: {excluded_sum}");
        let included_sum: f64 = split
            .iter()
            .map(|td| util::req_float(util::as_obj(td).unwrap(), "total_included"))
            .sum::<OdooResult<f64>>()
            .unwrap();
        assert!((included_sum - 108.9).abs() < 1e-9, "total_included conserved: {included_sum}");
        // total_included = total_excluded + sum(tax_amount) on each piece
        for td in &split {
            let td = util::as_obj(td).unwrap();
            let excluded = util::req_float(td, "total_excluded_currency").unwrap();
            let taxes: f64 = util::req_list(td, "taxes_data")
                .unwrap()
                .iter()
                .map(|data| util::req_float(util::as_obj(data).unwrap(), "tax_amount_currency"))
                .sum::<OdooResult<f64>>()
                .unwrap();
            assert_eq!(util::req_float(td, "total_included_currency").unwrap(), excluded + taxes);
        }
    }

    // -- `_split_base_line` (account_tax.py:3433) -----------------------------

    #[tokio::test]
    async fn test_split_base_line_splits_the_price_unit() {
        let env = test_env(Object::new());
        seed_currency_and_company(&env).await;
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        let base_line = Value::Object(vals! {
            "currency_id": v!(1),
            "price_unit": 100.0,
            "tax_details": Value::Object(vals! {
                "raw_total_excluded_currency": 100.0, "raw_total_excluded": 90.0,
                "raw_total_included_currency": 121.0, "raw_total_included": 108.9,
                "total_excluded_currency": 100.0, "total_excluded": 90.0,
                "taxes_data": v!([]),
            }),
        });
        let target_factors = v!([vals! {"factor": 0.5}, vals! {"factor": 0.5}]);
        let split = split::split_base_line(&recs, &base_line, &v!(1), &target_factors, None)
            .await
            .expect("split");
        assert_eq!(split.len(), 2);
        // each new base line takes its share of the price unit and the split
        // tax details (the fixture _prepare_base_line_for_taxes_computation
        // merges the record dict with the kwargs)
        assert_eq!(util::req_float(util::as_obj(&split[0]).unwrap(), "price_unit").unwrap(), 50.0);
        assert_eq!(util::req_float(util::as_obj(&split[1]).unwrap(), "price_unit").unwrap(), 50.0);
        assert_eq!(
            util::req_float(
                util::as_obj(&util::req(util::as_obj(&split[1]).unwrap(), "tax_details").unwrap()).unwrap(),
                "raw_total_excluded_currency",
            )
            .unwrap(),
            50.0,
        );
    }

    // -- `_partition_base_lines_taxes` (account_tax.py:3808) ------------------

    #[tokio::test]
    async fn test_partition_base_lines_taxes() {
        let env = test_env(Object::new());
        seed_currency_and_company(&env).await;
        tax_of(&env, 1, vals! {"amount_type": "percent"}).await;
        tax_of(&env, 2, vals! {"amount_type": "fixed"}).await;
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        let base_line = vals! {
            "tax_details": vals! {
                "taxes_data": v!([vals! {"tax": v!(1)}, vals! {"tax": v!(2)}]),
            },
        };
        // dispatch_exclude_function: exclude the taxes that cannot be discounted
        let (partition, has_taxes_to_exclude) = reduce::partition_base_lines_taxes(
            &recs,
            &[Value::Object(base_line)],
            &util::Exclude::NotDiscountable(None),
        )
        .await
        .expect("partition");
        assert!(has_taxes_to_exclude);
        assert_eq!(partition.len(), 1);
        let Value::Tuple(entry) = &partition[0] else { panic!("expected a tuple") };
        // the percent tax is kept, the fixed one excluded
        assert_eq!(entry[1], v!([1]));
        assert_eq!(entry[2], v!([2]));
    }

    // -- `_reduce_base_lines_with_grouping_function` (account_tax.py:3468) ----

    /// The docstring example: line1 of 1000 with a 100% distribution and line2
    /// of -100 with a 50% distribution aggregate to
    /// ((1000 * 1) + (-100 * 0.5)) / (1000 - 100) = 1.055555556 (i.e. 105.56%).
    #[tokio::test]
    async fn test_reduce_base_lines_aggregates_the_analytic_distribution() {
        let env = test_env(Object::new());
        seed_currency_and_company(&env).await;
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        let line1 = vals! {
            "currency_id": v!(1),
            "price_unit": 1000.0, "quantity": 1.0, "discount": 0.0,
            "tax_ids": v!([]),
            "analytic_distribution": vals! {"acc1": 100.0},
            "tax_details": vals! {
                "raw_total_excluded_currency": 1000.0, "raw_total_excluded": 900.0,
                "raw_total_included_currency": 1000.0, "raw_total_included": 900.0,
                "total_excluded_currency": 1000.0, "total_excluded": 900.0,
                "total_included_currency": 1000.0, "total_included": 900.0,
                "delta_total_excluded_currency": 0.0, "delta_total_excluded": 0.0,
                "taxes_data": v!([]),
            },
        };
        let line2 = vals! {
            "currency_id": v!(1),
            "price_unit": -100.0, "quantity": 1.0, "discount": 0.0,
            "tax_ids": v!([]),
            "analytic_distribution": vals! {"acc1": 50.0},
            "tax_details": vals! {
                "raw_total_excluded_currency": -100.0, "raw_total_excluded": -90.0,
                "raw_total_included_currency": -100.0, "raw_total_included": -90.0,
                "total_excluded_currency": -100.0, "total_excluded": -90.0,
                "total_included_currency": -100.0, "total_included": -90.0,
                "delta_total_excluded_currency": 0.0, "delta_total_excluded": 0.0,
                "taxes_data": v!([]),
            },
        };
        let reduced = reduce::reduce_base_lines_with_grouping_function(
            &recs,
            &[Value::Object(line1), Value::Object(line2)],
            None,
            None,
            None,
            &Value::Null,
        )
        .await
        .expect("reduce");
        assert_eq!(reduced.len(), 1);
        let reduced = util::as_obj(&reduced[0]).unwrap();
        // the price units are aggregated, the quantity removed
        assert_eq!(util::req_float(reduced, "price_unit").unwrap(), 900.0);
        assert_eq!(util::req_float(reduced, "quantity").unwrap(), 1.0);
        assert_eq!(util::req_float(reduced, "discount").unwrap(), 0.0);
        // ((1000 * 1) + (-100 * 0.5)) / (1000 - 100) = 1.055555556 as a factor,
        // i.e. 105.555556 % in the analytic distribution dict
        let distribution_value = util::req(reduced, "analytic_distribution").unwrap();
        let distribution = util::as_obj(&distribution_value).unwrap();
        let percentage = util::req_float(distribution, "acc1").unwrap();
        assert!((percentage - 9500.0 / 90.0).abs() < 1e-9, "got {percentage}");
    }

    /// A zero-aggregated line is removed (`currency_id.is_zero(price_unit)`).
    #[tokio::test]
    async fn test_reduce_base_lines_drops_the_zero_lines() {
        let env = test_env(Object::new());
        seed_currency_and_company(&env).await;
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        let line = vals! {
            "currency_id": v!(1),
            "price_unit": 50.0, "quantity": 1.0, "discount": 0.0,
            "tax_ids": v!([]),
            "analytic_distribution": Value::Null,
            "tax_details": vals! {
                "raw_total_excluded_currency": 50.0, "raw_total_excluded": 45.0,
                "raw_total_included_currency": 50.0, "raw_total_included": 45.0,
                "total_excluded_currency": 50.0, "total_excluded": 45.0,
                "total_included_currency": 50.0, "total_included": 45.0,
                "delta_total_excluded_currency": 0.0, "delta_total_excluded": 0.0,
                "taxes_data": v!([]),
            },
        };
        let cancelled = vals! {
            "currency_id": v!(1),
            "price_unit": -50.0, "quantity": 1.0, "discount": 0.0,
            "tax_ids": v!([]),
            "analytic_distribution": Value::Null,
            "tax_details": vals! {
                "raw_total_excluded_currency": -50.0, "raw_total_excluded": -45.0,
                "raw_total_included_currency": -50.0, "raw_total_included": -45.0,
                "total_excluded_currency": -50.0, "total_excluded": -45.0,
                "total_included_currency": -50.0, "total_included": -45.0,
                "delta_total_excluded_currency": 0.0, "delta_total_excluded": 0.0,
                "taxes_data": v!([]),
            },
        };
        let reduced = reduce::reduce_base_lines_with_grouping_function(
            &recs,
            &[Value::Object(line), Value::Object(cancelled)],
            None,
            None,
            None,
            &Value::Null,
        )
        .await
        .expect("reduce");
        assert!(reduced.is_empty());
    }

    // -- `_dispatch_return_of_merchandise_lines` (account_tax.py:4255) --------

    #[tokio::test]
    async fn test_dispatch_return_of_merchandise_lines() {
        let env = test_env(Object::new());
        seed_currency_and_company(&env).await;
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        let positive = vals! {
            "currency_id": v!(1),
            "product_id": v!(1),
            "quantity": 3.0, "price_unit": 10.0, "discount": 0.0,
            "tax_ids": v!([]),
            "tax_details": vals! {
                "raw_total_excluded_currency": 30.0, "raw_total_excluded": 27.0,
                "raw_total_included_currency": 30.0, "raw_total_included": 27.0,
                "total_excluded_currency": 30.0, "total_excluded": 27.0,
                "taxes_data": v!([]),
            },
        };
        let negative = vals! {
            "currency_id": v!(1),
            "product_id": v!(1),
            "quantity": -1.0, "price_unit": 10.0, "discount": 0.0,
            "tax_ids": v!([]),
            "tax_details": vals! {
                "raw_total_excluded_currency": -10.0, "raw_total_excluded": -9.0,
                "raw_total_included_currency": -10.0, "raw_total_included": -9.0,
                "total_excluded_currency": -10.0, "total_excluded": -9.0,
                "taxes_data": v!([]),
            },
        };
        let dispatched = dispatch::dispatch_return_of_merchandise_lines(
            &recs,
            &[Value::Object(positive), Value::Object(negative)],
            &v!(1),
        )
        .await
        .expect("dispatch");
        // the negative line is dispatched away
        assert_eq!(dispatched.len(), 1);
        let kept = util::as_obj(&dispatched[0]).unwrap();
        assert_eq!(util::req_float(kept, "quantity").unwrap(), 3.0);
        // the positive line carries the return of merchandise sub line
        let sub_lines = util::req_list(kept, "return_of_merchandise_base_lines").unwrap();
        assert_eq!(sub_lines.len(), 1);
        let sub = util::as_obj(&sub_lines[0]).unwrap();
        assert_eq!(util::req_float(sub, "quantity").unwrap(), -1.0);
        assert_eq!(util::req_float(sub, "price_unit").unwrap(), 10.0);
    }

    // -- `_dispatch_global_discount_lines` / `_squash_global_discount_lines` --

    #[tokio::test]
    async fn test_dispatch_global_discount_lines() {
        let env = test_env(Object::new());
        seed_currency_and_company(&env).await;
        tax_of(&env, 1, vals! {"amount_type": "percent"}).await;
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        let discount_line = vals! {
            "special_type": "global_discount",
            "currency_id": v!(1),
            "quantity": -1.0, "price_unit": -100.0, "discount": 0.0,
            "tax_ids": v!([]),
            "tax_details": vals! {
                "raw_total_excluded_currency": -100.0, "raw_total_excluded": -90.0,
                "raw_total_included_currency": -100.0, "raw_total_included": -90.0,
                "total_excluded_currency": -100.0, "total_excluded": -90.0,
                "taxes_data": v!([vals! {
                    "tax": v!(1),
                    "raw_tax_amount_currency": 0.0, "raw_tax_amount": 0.0,
                    "raw_base_amount_currency": -100.0, "raw_base_amount": -90.0,
                    "tax_amount_currency": 0.0, "tax_amount": 0.0,
                    "base_amount_currency": -100.0, "base_amount": -90.0,
                }]),
            },
        };
        let normal_line = vals! {
            "special_type": false,
            "currency_id": v!(1),
            "quantity": 1.0, "price_unit": 1000.0, "discount": 0.0,
            "tax_ids": v!([]),
            "tax_details": vals! {
                "raw_total_excluded_currency": 1000.0, "raw_total_excluded": 900.0,
                "raw_total_included_currency": 1000.0, "raw_total_included": 900.0,
                "total_excluded_currency": 1000.0, "total_excluded": 900.0,
                "taxes_data": v!([vals! {
                    "tax": v!(1),
                    "raw_tax_amount_currency": 0.0, "raw_tax_amount": 0.0,
                    "raw_base_amount_currency": 1000.0, "raw_base_amount": 900.0,
                    "tax_amount_currency": 0.0, "tax_amount": 0.0,
                    "base_amount_currency": 1000.0, "base_amount": 900.0,
                }]),
            },
        };
        let dispatched = dispatch::dispatch_global_discount_lines(
            &recs,
            &[Value::Object(discount_line), Value::Object(normal_line)],
            &v!(1),
        )
        .await
        .expect("dispatch");
        // the global discount line is dispatched away
        assert_eq!(dispatched.len(), 1);
        let kept = util::as_obj(&dispatched[0]).unwrap();
        assert_eq!(util::req(kept, "special_type").unwrap(), v!(false));
        // the normal line carries the discount sub line
        let sub_lines = util::req_list(kept, "discount_base_lines").unwrap();
        assert_eq!(sub_lines.len(), 1);
        let sub = util::as_obj(&sub_lines[0]).unwrap();
        assert_eq!(util::req(sub, "special_type").unwrap(), v!("global_discount"));
    }

    #[tokio::test]
    async fn test_squash_global_discount_lines() {
        let env = test_env(Object::new());
        seed_currency_and_company(&env).await;
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        let parent = Value::Object(vals! {
            "quantity": 1.0,
            "tax_details": tax_details_of(Vec::new()),
            "discount_base_lines": v!([vals! {
                "quantity": -0.5,
                "tax_details": tax_details_of(Vec::new()),
            }]),
        });
        // the totals of the fixture are 10.0/9.0/12.1/10.89: the merge doubles them
        let mut base_lines = vec![parent.clone()];
        dispatch::squash_global_discount_lines(&recs, &mut base_lines, &v!(1))
            .await
            .expect("squash");
        let squashed = util::as_obj(&base_lines[0]).unwrap();
        let squashed_details_value = util::req(squashed, "tax_details").unwrap();
        let squashed_details = util::as_obj(&squashed_details_value).unwrap();
        assert_eq!(util::req_float(squashed_details, "total_excluded_currency").unwrap(), 20.0);
        // the manual amounts are fixed on the lines having sub lines
        assert_eq!(util::req_float(squashed, "manual_total_excluded_currency").unwrap(), 20.0);
        let _ = parent;
    }

    // -- `_squash_return_of_merchandise_lines` (account_tax.py:4354) ----------

    #[tokio::test]
    async fn test_squash_return_of_merchandise_lines() {
        let env = test_env(Object::new());
        seed_currency_and_company(&env).await;
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        let parent = Value::Object(vals! {
            "quantity": 3.0,
            "tax_details": tax_details_of(Vec::new()),
            "return_of_merchandise_base_lines": v!([vals! {
                "quantity": -1.0,
                "tax_details": tax_details_of(Vec::new()),
            }]),
        });
        let mut base_lines = vec![parent.clone()];
        dispatch::squash_return_of_merchandise_lines(&recs, &mut base_lines, &v!(1))
            .await
            .expect("squash");
        let squashed = util::as_obj(&base_lines[0]).unwrap();
        // quantity += sub quantity; the tax details are merged
        assert_eq!(util::req_float(squashed, "quantity").unwrap(), 2.0);
        let squashed_details_value = util::req(squashed, "tax_details").unwrap();
        let squashed_details = util::as_obj(&squashed_details_value).unwrap();
        assert_eq!(util::req_float(squashed_details, "total_excluded_currency").unwrap(), 20.0);
        assert_eq!(util::req_float(squashed, "manual_total_excluded_currency").unwrap(), 20.0);
        let _ = parent;
    }

    // -- the empty-input paths of the discount / down payment preparation ----

    #[tokio::test]
    async fn test_prepare_global_discount_lines_without_base_lines() {
        let env = test_env(Object::new());
        seed_currency_and_company(&env).await;
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        let ret = recs
            .call(
                "_prepare_global_discount_lines",
                &[v!([]), v!(1), v!("percent"), v!(10.0)],
                &Object::new(),
            )
            .await
            .expect("_prepare_global_discount_lines");
        let Ret::Value(result) = ret else { panic!("expected a value") };
        assert!(util::value_list(&result).unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_prepare_base_lines_for_down_payment_and_down_payment_lines_without_base_lines() {
        let env = test_env(Object::new());
        seed_currency_and_company(&env).await;
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        let ret = recs
            .call("_prepare_base_lines_for_down_payment", &[v!([]), v!(1)], &Object::new())
            .await
            .expect("_prepare_base_lines_for_down_payment");
        let Ret::Value(result) = ret else { panic!("expected a value") };
        assert!(util::value_list(&result).unwrap().is_empty());
        let ret = recs
            .call(
                "_prepare_down_payment_lines",
                &[v!([]), v!(1), v!("percent"), v!(10.0)],
                &Object::new(),
            )
            .await
            .expect("_prepare_down_payment_lines");
        let Ret::Value(result) = ret else { panic!("expected a value") };
        assert!(util::value_list(&result).unwrap().is_empty());
    }

    // -- `_get_delta_amount_to_reach_target` (account_tax.py:4381) ------------

    #[tokio::test]
    async fn test_get_delta_amount_to_reach_target() {
        let env = test_env(Object::new());
        seed_currency_and_company(&env).await;
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        // the raw amount already rounds to the target: no delta
        let delta = edi::get_delta_amount_to_reach_target(&recs, 100.0, &Value::Bool(false), 100.0, 3, Some(2))
            .await
            .unwrap();
        assert_eq!(delta, 0.0);
        // raw above the upper bound: the delta brings it back onto the target
        let delta = edi::get_delta_amount_to_reach_target(&recs, 100.0, &Value::Bool(false), 100.01, 3, Some(2))
            .await
            .unwrap();
        assert!((delta - (-0.006)).abs() < 1e-9, "got {delta}");
        // raw below the lower bound
        let delta = edi::get_delta_amount_to_reach_target(&recs, 100.0, &Value::Bool(false), 99.99, 3, Some(2))
            .await
            .unwrap();
        assert!((delta - 0.005).abs() < 1e-9, "got {delta}");
        // with a target currency, the rounding comes from currency.rounding (0.01)
        let delta = edi::get_delta_amount_to_reach_target(&recs, 100.0, &v!(1), 99.99, 3, None)
            .await
            .unwrap();
        assert!((delta - 0.005).abs() < 1e-9, "got {delta}");
        // through the registered method
        let ret = recs
            .call(
                "_get_delta_amount_to_reach_target",
                &[v!(100.0), Value::Bool(false), v!(99.99), v!(3), v!(2)],
                &Object::new(),
            )
            .await
            .expect("_get_delta_amount_to_reach_target");
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert!((value.to_f64().unwrap() - 0.005).abs() < 1e-9);
    }

    // -- `_round_raw_total_excluded` (account_tax.py:4429) --------------------

    #[tokio::test]
    async fn test_round_raw_total_excluded_rounds_the_raw_amounts() {
        let env = test_env(Object::new());
        seed_currency_and_company(&env).await;
        let recs = env.model("account.tax").browse(vec![Id::Db(1)]);
        let line1 = vals! {
            "currency_id": v!(1),
            "tax_details": vals! {"raw_total_excluded_currency": 10.005, "taxes_data": v!([])},
        };
        let line2 = vals! {
            "currency_id": v!(1),
            "tax_details": vals! {"raw_total_excluded_currency": 20.004, "taxes_data": v!([])},
        };
        let mut base_lines = vec![Value::Object(line1), Value::Object(line2)];
        edi::round_raw_total_excluded(&recs, &mut base_lines, &v!(1), 2, false, true)
            .await
            .expect("round");
        // HALF-UP at 2 digits
        assert_eq!(
            util::req_float(
                util::as_obj(&util::req(util::as_obj(&base_lines[0]).unwrap(), "tax_details").unwrap()).unwrap(),
                "raw_total_excluded_currency",
            )
            .unwrap(),
            10.01,
        );
        assert_eq!(
            util::req_float(
                util::as_obj(&util::req(util::as_obj(&base_lines[1]).unwrap(), "tax_details").unwrap()).unwrap(),
                "raw_total_excluded_currency",
            )
            .unwrap(),
            20.0,
        );
    }

    // -- `_get_gross_total_without_tax` (account_tax.py:4501) -----------------

    #[test]
    fn test_get_gross_total_without_tax() {
        // discount_factor = 1 - 10/100: the raw total reverts the discount
        let base_line = vals! {
            "discount": 10.0, "price_unit": 25.0, "quantity": 4.0, "rate": 2.0,
            "tax_details": vals! {"raw_total_excluded_currency": 90.0, "raw_total_excluded": 81.0},
        };
        let gross =
            edi::get_gross_total_without_tax(&Value::Object(base_line.clone()), true, false, None).unwrap();
        assert!((gross - 100.0).abs() < 1e-9, "got {gross}");

        // a zero discount factor falls back on price_unit * quantity (foreign
        // currency) or divides by the rate (company currency)
        let zero_discount = vals! {
            "discount": 100.0, "price_unit": 25.0, "quantity": 4.0, "rate": 2.0,
            "tax_details": vals! {"raw_total_excluded_currency": 0.0, "raw_total_excluded": 0.0},
        };
        let gross = edi::get_gross_total_without_tax(&Value::Object(zero_discount.clone()), true, false, None).unwrap();
        assert!((gross - 100.0).abs() < 1e-9, "got {gross}");
        let gross = edi::get_gross_total_without_tax(&Value::Object(zero_discount.clone()), false, false, None).unwrap();
        assert!((gross - 50.0).abs() < 1e-9, "got {gross}");
        // no rate: 0.0
        let no_rate = vals! {
            "discount": 100.0, "price_unit": 25.0, "quantity": 4.0, "rate": 0.0,
            "tax_details": vals! {"raw_total_excluded_currency": 0.0, "raw_total_excluded": 0.0},
        };
        let gross = edi::get_gross_total_without_tax(&Value::Object(no_rate), false, false, None).unwrap();
        assert_eq!(gross, 0.0);

        // the distributed global discount is removed before reverting the
        // line discount
        let with_discount_base_lines = vals! {
            "discount": 10.0, "price_unit": 25.0, "quantity": 4.0, "rate": 2.0,
            "discount_base_lines": v!([vals! {
                "tax_details": vals! {"raw_total_excluded_currency": 5.0, "raw_total_excluded": 4.5},
            }]),
            "tax_details": vals! {"raw_total_excluded_currency": 90.0, "raw_total_excluded": 81.0},
        };
        let gross =
            edi::get_gross_total_without_tax(&Value::Object(with_discount_base_lines.clone()), true, true, None)
                .unwrap();
        assert!((gross - (85.0 / 0.9)).abs() < 1e-9, "got {gross}");
        // precision_digits rounds the result
        let gross = edi::get_gross_total_without_tax(&Value::Object(with_discount_base_lines), true, true, Some(2))
            .unwrap();
        assert!((gross - 94.44).abs() < 1e-9, "got {gross}");
        let _ = base_line;
    }

    // -- the test stubs of the not-yet-ported units ---------------------------

    /// `str` keys of the tax data of `_normalize_target_factors`, ported from
    /// account_tax.py:1836-1870 as a test fixture for unit account_tax_3.
    fn stub_normalize_target_factors<'a>(
        _recs: &'a Records,
        args: &'a [Value],
        kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> Pin<Box<dyn Future<Output = OdooResult<Ret>> + Send + 'a>> {
        Box::pin(async move {
            let mut p = Params::new(args, kwargs);
            let target_factors: Vec<Value> = util::required(&mut p, "target_factors")?;
            let allow_negative_factors: bool = p.get("allow_negative_factors", false)?;
            p.done()?;
            let mut factors: Vec<(usize, f64)> = Vec::new();
            for (i, target_factor) in target_factors.iter().enumerate() {
                let factor = util::req_float(util::as_obj(target_factor)?, "factor")?;
                factors.push((i, if allow_negative_factors { factor } else { factor.abs() }));
            }
            let mut plus_factors: Vec<(usize, f64)> =
                factors.iter().copied().filter(|(_, factor)| *factor >= 0.0).collect();
            let mut neg_factors: Vec<(usize, f64)> =
                factors.iter().copied().filter(|(_, factor)| *factor < 0.0).collect();
            // plus_factors.sort(key=lambda x: x[1], reverse=True)
            plus_factors.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            neg_factors.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
            let sum_of_factors: f64 = factors.iter().map(|(_, factor)| factor).sum();
            let plus_sum_of_factors: f64 = plus_factors.iter().map(|(_, factor)| factor).sum();
            let neg_sum_of_factors: f64 = neg_factors.iter().map(|(_, factor)| -factor).sum();
            let normalized = |entries: &[(usize, f64)], sum: f64| -> Vec<Value> {
                entries
                    .iter()
                    .map(|(index, factor)| {
                        let normalized =
                            if sum != 0.0 { factor / sum } else { 1.0 / entries.len().max(1) as f64 };
                        Value::from((*index as i64, normalized))
                    })
                    .collect()
            };
            Ok(Ret::Value(Value::Object(vals! {
                "plus_factors": Value::from_vec(normalized(&plus_factors, plus_sum_of_factors)),
                "neg_factors": Value::from_vec(normalized(&neg_factors, neg_sum_of_factors)),
                "sum_of_factors": Value::from(sum_of_factors),
                "plus_sum_of_factors": Value::from(plus_sum_of_factors),
                "neg_sum_of_factors": Value::from(neg_sum_of_factors),
            })))
        })
    }

    /// Python 3's `round(x)`: nearest integer, ties going to the even one.
    fn py3_round(x: f64) -> i64 {
        let floor = x.floor();
        let diff = x - floor;
        if diff > 0.5 {
            (floor + 1.0) as i64
        } else if diff < 0.5 {
            floor as i64
        } else if (floor as i64) % 2 == 0 {
            floor as i64
        } else {
            (floor + 1.0) as i64
        }
    }

    /// `_distribute_delta_amount_smoothly`, ported from
    /// account_tax.py:1873-1938 as a test fixture for unit account_tax_3.
    fn stub_distribute_delta_amount_smoothly<'a>(
        recs: &'a Records,
        args: &'a [Value],
        kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> Pin<Box<dyn Future<Output = OdooResult<Ret>> + Send + 'a>> {
        Box::pin(async move {
            let mut p = Params::new(args, kwargs);
            let precision_digits: i64 = util::required(&mut p, "precision_digits")?;
            let delta_amount: f64 = util::required(&mut p, "delta_amount")?;
            let target_factors: Vec<Value> = util::required(&mut p, "target_factors")?;
            let allow_negative_factors: bool = p.get("allow_negative_factors", false)?;
            p.done()?;
            if target_factors.is_empty() {
                return Ok(Ret::Value(v!([])));
            }
            let precision_rounding = 10f64.powi(-precision_digits as i32);
            let mut amounts_to_distribute: Vec<f64> = vec![0.0; target_factors.len()];
            if odoo_tools::float_utils::float_is_zero(delta_amount, Some(precision_digits), None)? {
                return Ok(Ret::Value(Value::from_vec(
                    amounts_to_distribute.into_iter().map(Value::from).collect::<Vec<_>>(),
                )));
            }
            let sign: f64 = if delta_amount < 0.0 { -1.0 } else { 1.0 };

            let normalize = util::ret_value(
                recs
                    .call(
                        "_normalize_target_factors",
                        &[Value::from_vec(target_factors.clone())],
                        &vals! {"allow_negative_factors": allow_negative_factors},
                    )
                    .await?,
                "_normalize_target_factors",
            )?;
            let normalize = util::as_obj(&normalize)?;
            let sum_of_factors = util::req_float(normalize, "sum_of_factors")?;
            let plus_sum = util::req_float(normalize, "plus_sum_of_factors")?;
            let neg_sum = util::req_float(normalize, "neg_sum_of_factors")?;
            let plus_delta_factor = if sum_of_factors != 0.0 { plus_sum / sum_of_factors } else { 0.0 };
            let neg_delta_factor = if sum_of_factors != 0.0 { neg_sum / sum_of_factors } else { 0.0 };

            for (sign_factor, factors_key, delta_factor) in
                [(1.0, "plus_factors", plus_delta_factor), (-1.0, "neg_factors", neg_delta_factor)]
            {
                let signed_factors: Vec<(usize, f64)> = util::req_list(normalize, factors_key)?
                    .iter()
                    .map(util::index_factor)
                    .collect::<OdooResult<Vec<_>>>()?;
                let nb_of_errors = py3_round((delta_amount * delta_factor / precision_rounding).abs());
                let mut remaining_errors = nb_of_errors;

                for (index, factor) in &signed_factors {
                    if remaining_errors == 0 {
                        break;
                    }
                    let nb_of_amount_to_distribute = py3_round(sign_factor * factor * nb_of_errors as f64)
                        .min(remaining_errors);
                    remaining_errors -= nb_of_amount_to_distribute;
                    let amount_to_distribute =
                        sign_factor * sign * nb_of_amount_to_distribute as f64 * precision_rounding;
                    amounts_to_distribute[*index] += amount_to_distribute;
                }

                // Distribute the remaining cents across the factors.
                for index in 0..remaining_errors as usize {
                    if let Some((index, _)) = signed_factors.get(index) {
                        amounts_to_distribute[*index] += sign_factor * sign * precision_rounding;
                    }
                }
            }
            Ok(Ret::Value(Value::from_vec(
                amounts_to_distribute.into_iter().map(Value::from).collect::<Vec<_>>(),
            )))
        })
    }

    /// The `{**kwargs, 'record': record, ...}` shape of
    /// `_prepare_base_line_for_taxes_computation` (account_tax.py:1596), as a
    /// test fixture for unit account_tax_3: the record dict fields merged with
    /// the kwargs (the real method loads the fields through
    /// `_get_base_line_field_value_from_record`, which reads them from the
    /// dict records the tests pass).
    fn stub_prepare_base_line_for_taxes_computation<'a>(
        _recs: &'a Records,
        args: &'a [Value],
        kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> Pin<Box<dyn Future<Output = OdooResult<Ret>> + Send + 'a>> {
        Box::pin(async move {
            let mut p = Params::new(args, kwargs);
            let record: Value = util::required(&mut p, "record")?;
            let (_, extra) = p.remaining();
            let mut base_line = match &record {
                Value::Object(record) => record.clone(),
                _ => Object::new(),
            };
            for (key, value) in &extra {
                base_line.insert(key.clone(), value.clone());
            }
            base_line.insert("record".to_string(), record);
            Ok(Ret::Value(Value::Object(base_line)))
        })
    }

    /// `_prepare_tax_line_repartition_grouping_key` (account_tax.py:2385), as
    /// a test fixture for unit account_tax_3: the grouping key of the tax
    /// line, taken from its 'grouping_key' entry.
    fn stub_prepare_tax_line_repartition_grouping_key<'a>(
        _recs: &'a Records,
        args: &'a [Value],
        kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> Pin<Box<dyn Future<Output = OdooResult<Ret>> + Send + 'a>> {
        Box::pin(async move {
            let mut p = Params::new(args, kwargs);
            let tax_line: Value = util::required(&mut p, "tax_line")?;
            p.done()?;
            let tax_line = util::as_obj(&tax_line)?;
            Ok(Ret::Value(util::req(tax_line, "grouping_key")?))
        })
    }

    /// `_is_price_included(document_tax_mode)` (account_tax.py:905), as a test
    /// fixture for unit account_tax_2: the `price_include` field of the tax.
    fn stub_is_price_included<'a>(
        recs: &'a Records,
        args: &'a [Value],
        kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> Pin<Box<dyn Future<Output = OdooResult<Ret>> + Send + 'a>> {
        Box::pin(async move {
            let mut p = Params::new(args, kwargs);
            let _document_tax_mode: Option<Value> = p.opt("document_tax_mode")?;
            p.done()?;
            let price_include = recs.get("price_include").await?;
            Ok(Ret::Value(price_include))
        })
    }

    /// `res.currency.round(value)` (res_currency.py:81) and
    /// `res.currency.is_zero(value)` (res_currency.py:95), as test fixtures
    /// for unit base-res-currency.
    fn currency_stubs() -> Vec<Method> {
        fn stub_round<'a>(
            recs: &'a Records,
            args: &'a [Value],
            kwargs: &'a Object,
            _cx: &'a mut MethodCtx,
        ) -> Pin<Box<dyn Future<Output = OdooResult<Ret>> + Send + 'a>> {
            Box::pin(async move {
                let mut p = Params::new(args, kwargs);
                let value: f64 = util::required(&mut p, "value")?;
                p.done()?;
                let rounding = recs.get("rounding").await?.to_f64().unwrap_or(0.01);
                Ok(Ret::Value(Value::from(odoo_tools::float_utils::float_round(
                    value,
                    None,
                    Some(rounding),
                    odoo_tools::float_utils::RoundingMethod::HalfUp,
                )?)))
            })
        }
        fn stub_is_zero<'a>(
            recs: &'a Records,
            args: &'a [Value],
            kwargs: &'a Object,
            _cx: &'a mut MethodCtx,
        ) -> Pin<Box<dyn Future<Output = OdooResult<Ret>> + Send + 'a>> {
            Box::pin(async move {
                let mut p = Params::new(args, kwargs);
                let value: f64 = util::required(&mut p, "value")?;
                p.done()?;
                let rounding = recs.get("rounding").await?.to_f64().unwrap_or(0.01);
                Ok(Ret::Value(Value::from(odoo_tools::float_utils::float_is_zero(
                    value,
                    None,
                    Some(rounding),
                )?)))
            })
        }
        vec![
            Method::new("round", stub_round),
            Method::new("is_zero", stub_is_zero),
        ]
    }

    /// The test stubs standing in for the not-yet-ported units, registered on
    /// `account.tax` next to the unit's own methods.
    fn test_stubs() -> Vec<Method> {
        vec![
            Method::new("_normalize_target_factors", stub_normalize_target_factors).model(),
            Method::new("_distribute_delta_amount_smoothly", stub_distribute_delta_amount_smoothly).model(),
            Method::new("_prepare_base_line_for_taxes_computation", stub_prepare_base_line_for_taxes_computation).model(),
            Method::new("_prepare_tax_line_repartition_grouping_key", stub_prepare_tax_line_repartition_grouping_key).model(),
            Method::new("_is_price_included", stub_is_price_included).model(),
        ]
    }
}
