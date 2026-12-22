//! Port of `odoo/addons/account/models/account_partial_reconcile.py` (unit
//! account-mdl-account_partial_reconcile): `AccountPartialReconcile`
//! (`account.partial.reconcile`), the partial reconciliations between journal
//! items and the tax cash-basis machinery they drive.
//!
//! The method bodies live in the submodules next to this file: `computes`
//! (the constraint and compute methods), `crud` (the low-level methods:
//! `unlink`, `create`, the payment resets and the matching numbers) and
//! `cash_basis` (the cash-basis collection, line value preparation, grouping
//! keys and entry creation).

#[path = "account_partial_reconcile/computes.rs"]
mod computes;
#[path = "account_partial_reconcile/crud.rs"]
mod crud;
#[path = "account_partial_reconcile/cash_basis.rs"]
mod cash_basis;

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, IndexSpec};
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// Shared helpers (the conventions of the dynamic calls between models).
// ---------------------------------------------------------------------------

/// The value of a `Ret`, for the dynamic calls that return one.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The records of a `Ret`, for the dynamic calls that return a recordset. A
/// `Value` response is taken as a list of ids, like the RPC convention.
pub(crate) fn into_recs(ret: Ret, model: &Records) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        Ret::Value(value) => Ok(model.browse(ids_of_value(&value))),
        Ret::None => Ok(model.browse(())),
    }
}

/// The record ids a dynamic-call argument stands for (an id, a list of ids or
/// a falsy value).
pub(crate) fn ids_of_value(value: &Value) -> Vec<odoo_orm::identifiers::Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(odoo_orm::identifiers::Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(odoo_orm::identifiers::Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// The ids of a recordset as the `Value` a dynamic-call argument carries (an
/// empty recordset gives `False`, the RPC convention of the dynamic calls).
pub(crate) fn rec_ids_value_of(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        match id.as_i64() {
            Some(id) => ids.push(Value::Int(id)),
            None => {
                return Err(OdooError::internal(
                    "cannot pass a not-yet-saved recordset through a dynamic call",
                ));
            }
        }
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// Python `.ids`: the database ids of a recordset as a list `Value`, possibly
/// empty (new ids are skipped; the callers pass saved recordsets, as Python
/// does).
pub(crate) fn ids_list_value_of(recs: &Records) -> Vec<Value> {
    recs.ids().iter().filter_map(|id| id.as_i64().map(Value::Int)).collect()
}

/// The id of a many2one as the `Value` a `create`/`write` vals dict carries
/// (Python `.id`: `False` when the recordset is empty).
pub(crate) fn m2o_id_value(recs: &Records) -> Value {
    match recs.ids().first() {
        Some(id) => id.to_value(),
        None => Value::Bool(false),
    }
}

/// A command triple as a `Value` (`(code, id, values)`), for the x2many vals.
pub(crate) fn command_triple(code: odoo::value::Command, middle: i64, value: Value) -> Value {
    Value::Tuple(vec![Value::Int(code.code()), Value::Int(middle), value])
}

/// A float field read through the cache (`partial.amount`): an internal error
/// when the value is not a number, like Python's `TypeError` on `None + x`.
pub(crate) fn val_f64(value: &Value, what: &str) -> OdooResult<f64> {
    value
        .to_f64()
        .ok_or_else(|| OdooError::internal(format!("{what} is not a number ({})", value.py_repr())))
}

/// A tiny insertion-ordered `i64 -> V` map, standing for the Python dicts
/// keyed by record ids (`_update_matching_number`'s `number2lines` and
/// `_collect_tax_cash_basis_values`' per-move map): the iteration order is the
/// insertion order, like Python's dicts, and `insert` overwrites in place.
pub(crate) struct OrderedIdMap<V>(Vec<(i64, V)>);

impl<V> OrderedIdMap<V> {
    pub fn new() -> OrderedIdMap<V> {
        OrderedIdMap(Vec::new())
    }

    /// Python: `key in d`.
    pub fn contains_key(&self, key: i64) -> bool {
        self.0.iter().any(|(k, _)| *k == key)
    }

    /// Python: `len(d)`.
    #[allow(dead_code)] // used by the unit tests of the submodules
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the map is empty (`len` is only compiled for the tests; the
    /// pair keeps the clippy contract complete).
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Python: `d.get(key)`.
    pub fn get(&self, key: i64) -> Option<&V> {
        self.0.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    /// Python: `d[key]` for writing (the key must exist, like the Python code
    /// that raises KeyError on a missing one).
    pub fn get_mut(&mut self, key: i64) -> Option<&mut V> {
        self.0.iter_mut().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    /// Python: `d[key] = value` — overwrite in place when present, append
    /// otherwise (keeps the insertion order of the other entries).
    pub fn insert(&mut self, key: i64, value: V) {
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some((_, slot)) => *slot = value,
            None => self.0.push((key, value)),
        }
    }

    /// Python: `d.pop(key)`.
    pub fn shift_remove(&mut self, key: i64) -> Option<V> {
        let index = self.0.iter().position(|(k, _)| *k == key)?;
        Some(self.0.remove(index).1)
    }

    /// Python: `d.items()`.
    pub fn iter(&self) -> impl Iterator<Item = (i64, &V)> {
        self.0.iter().map(|(k, v)| (*k, v))
    }

    /// Python: `d.values()`.
    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.0.iter().map(|(_, v)| v)
    }

    /// Python: `{k: v for k, v in d.items() if f(v)}`.
    pub fn retain(&mut self, mut keep: impl FnMut(i64, &V) -> bool) {
        self.0.retain(|(k, v)| keep(*k, v));
    }
}

impl<V> Default for OrderedIdMap<V> {
    fn default() -> OrderedIdMap<V> {
        OrderedIdMap::new()
    }
}

// ---------------------------------------------------------------------------
// `AccountPartialReconcile` (account_partial_reconcile.py:11).
// ---------------------------------------------------------------------------

/// `class AccountPartialReconcile(models.Model)` (account_partial_reconcile.py:11):
/// `_name = 'account.partial.reconcile'`, `_description = "Partial Reconcile"`.
pub struct AccountPartialReconcile;

impl ModelDef for AccountPartialReconcile {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.partial.reconcile")       // _name
            .description("Partial Reconcile")              // _description
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // ==== Reconciliation fields ====
            FieldDef::many2one("debit_move_id", "account.move.line").required(true).index(true),
            FieldDef::many2one("credit_move_id", "account.move.line").required(true).index(true),
            FieldDef::many2one("full_reconcile_id", "account.full.reconcile")
                .string("Full Reconcile").copy(false).index(IndexSpec::BTreeNotNull),
            FieldDef::many2one("exchange_move_id", "account.move").index(IndexSpec::BTreeNotNull),
            // this field will be used upon the posting of the invoice, to know
            // if we can keep the partial or if the user has to re-do entirely
            // the reconciliaion (in case fundamental values changed for the
            // cash basis)
            FieldDef::json("draft_caba_move_vals")
                .string("Values that created the draft cash-basis entry"),
            // ==== Currency fields ====
            FieldDef::many2one("company_currency_id", "res.currency")
                .string("Company Currency").related("company_id.currency_id")
                .help("Utility field to express amount currency"),
            FieldDef::many2one("debit_currency_id", "res.currency").store(true)
                .related("debit_move_id.currency_id").precompute(true)
                .string("Currency of the debit journal item."),
            FieldDef::many2one("credit_currency_id", "res.currency").store(true)
                .related("credit_move_id.currency_id").precompute(true)
                .string("Currency of the credit journal item."),
            // ==== Amount fields ====
            FieldDef::monetary("amount", "company_currency_id")
                .help("Always positive amount concerned by this matching expressed in the company currency."),
            FieldDef::monetary("debit_amount_currency", "debit_currency_id")
                .help("Always positive amount concerned by this matching expressed in the debit line foreign currency."),
            FieldDef::monetary("credit_amount_currency", "credit_currency_id")
                .help("Always positive amount concerned by this matching expressed in the credit line foreign currency."),
            // ==== Other fields ====
            FieldDef::many2one("company_id", "res.company").string("Company")
                .store(true).readonly(false).index(true).precompute(true)
                .compute("_compute_company_id"),
            // used to determine at which date this reconciliation needs to be
            // shown on the aged receivable/payable reports
            FieldDef::date("max_date").string("Max Date of Matched Lines")
                .store(true).precompute(true).compute("_compute_max_date"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new(
                "_check_required_computed_currencies",
                computes::_check_required_computed_currencies,
            )
            .constrains(&["debit_currency_id", "credit_currency_id"]),
            Method::new("_compute_max_date", computes::_compute_max_date)
                .depends(&["debit_move_id.date", "credit_move_id.date"]),
            Method::new("_compute_company_id", computes::_compute_company_id)
                .depends(&["debit_move_id", "credit_move_id"]),
            Method::new("unlink", crud::unlink),
            Method::new("create", crud::create).create_multi(),
            Method::new("_get_to_update_payments", crud::_get_to_update_payments),
            Method::new("_update_matching_number", crud::_update_matching_number).model(),
            Method::new("_collect_tax_cash_basis_values", cash_basis::_collect_tax_cash_basis_values),
            Method::new(
                "_prepare_cash_basis_base_line_vals",
                cash_basis::_prepare_cash_basis_base_line_vals,
            )
            .model(),
            Method::new(
                "_prepare_cash_basis_counterpart_base_line_vals",
                cash_basis::_prepare_cash_basis_counterpart_base_line_vals,
            )
            .model(),
            Method::new(
                "_prepare_cash_basis_tax_line_vals",
                cash_basis::_prepare_cash_basis_tax_line_vals,
            )
            .model(),
            Method::new(
                "_prepare_cash_basis_counterpart_tax_line_vals",
                cash_basis::_prepare_cash_basis_counterpart_tax_line_vals,
            )
            .model(),
            Method::new(
                "_get_cash_basis_base_line_grouping_key_from_vals",
                cash_basis::_get_cash_basis_base_line_grouping_key_from_vals,
            )
            .model(),
            Method::new(
                "_get_cash_basis_base_line_grouping_key_from_record",
                cash_basis::_get_cash_basis_base_line_grouping_key_from_record,
            )
            .model(),
            Method::new(
                "_get_cash_basis_tax_line_grouping_key_from_vals",
                cash_basis::_get_cash_basis_tax_line_grouping_key_from_vals,
            )
            .model(),
            Method::new(
                "_get_cash_basis_tax_line_grouping_key_from_record",
                cash_basis::_get_cash_basis_tax_line_grouping_key_from_record,
            )
            .model(),
            Method::new("_create_tax_cash_basis_moves", cash_basis::_create_tax_cash_basis_moves),
            Method::new("_get_draft_caba_move_vals", cash_basis::_get_draft_caba_move_vals),
            Method::new("_set_draft_caba_move_vals", cash_basis::_set_draft_caba_move_vals),
        ]
    }
}

/// The classes of this unit file, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountPartialReconcile)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_class_with_its_meta() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        let meta = defs[0].meta();
        assert_eq!(meta.name.as_deref(), Some("account.partial.reconcile"));
        assert_eq!(meta.description.as_deref(), Some("Partial Reconcile"));
        assert_eq!(defs[0].module(), "account");
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = AccountPartialReconcile.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "debit_move_id",
                "credit_move_id",
                "full_reconcile_id",
                "exchange_move_id",
                "draft_caba_move_vals",
                "company_currency_id",
                "debit_currency_id",
                "credit_currency_id",
                "amount",
                "debit_amount_currency",
                "credit_amount_currency",
                "company_id",
                "max_date",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // `debit_move_id = fields.Many2one('account.move.line', index=True, required=True)`
        let debit = field("debit_move_id");
        assert_eq!(debit.comodel(), Some("account.move.line"));
        assert_eq!(debit.required, Some(true));
        assert_eq!(debit.index, Some(IndexSpec::BTree));
        // `full_reconcile_id`: copy=False, index='btree_not_null'
        let full = field("full_reconcile_id");
        assert_eq!(full.string.as_deref(), Some("Full Reconcile"));
        assert_eq!(full.copy, Some(false));
        assert_eq!(full.index, Some(IndexSpec::BTreeNotNull));
        assert_eq!(field("exchange_move_id").index, Some(IndexSpec::BTreeNotNull));
        // the Json field
        let draft = field("draft_caba_move_vals");
        assert_eq!(draft.ty, odoo_orm::fields::FieldType::Json);
        assert_eq!(
            draft.string.as_deref(),
            Some("Values that created the draft cash-basis entry"),
        );
        // the stored related currencies
        let debit_currency = field("debit_currency_id");
        assert_eq!(debit_currency.related.as_deref(), Some("debit_move_id.currency_id"));
        assert_eq!(debit_currency.store, Some(true));
        assert_eq!(debit_currency.precompute, Some(true));
        // the monetary fields carry their currency_field
        let amount = field("amount");
        assert_eq!(
            amount.help.as_deref(),
            Some("Always positive amount concerned by this matching expressed in the company currency."),
        );
        assert!(matches!(
            &amount.args,
            odoo_orm::fields::FieldArgs::Monetary { currency_field: Some(name) } if name == "company_currency_id",
        ));
        assert!(matches!(
            &field("debit_amount_currency").args,
            odoo_orm::fields::FieldArgs::Monetary { currency_field: Some(name) } if name == "debit_currency_id",
        ));
        // `max_date`
        let max_date = field("max_date");
        assert_eq!(max_date.ty, odoo_orm::fields::FieldType::Date);
        assert_eq!(max_date.string.as_deref(), Some("Max Date of Matched Lines"));
        assert_eq!(max_date.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_max_date"));
        assert_eq!(max_date.store, Some(true));
        assert_eq!(max_date.precompute, Some(true));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = AccountPartialReconcile.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_check_required_computed_currencies",
                "_compute_max_date",
                "_compute_company_id",
                "unlink",
                "create",
                "_get_to_update_payments",
                "_update_matching_number",
                "_collect_tax_cash_basis_values",
                "_prepare_cash_basis_base_line_vals",
                "_prepare_cash_basis_counterpart_base_line_vals",
                "_prepare_cash_basis_tax_line_vals",
                "_prepare_cash_basis_counterpart_tax_line_vals",
                "_get_cash_basis_base_line_grouping_key_from_vals",
                "_get_cash_basis_base_line_grouping_key_from_record",
                "_get_cash_basis_tax_line_grouping_key_from_vals",
                "_get_cash_basis_tax_line_grouping_key_from_record",
                "_create_tax_cash_basis_moves",
                "_get_draft_caba_move_vals",
                "_set_draft_caba_move_vals",
            ]
        );
        // the decorators: @api.constrains / @api.depends / @api.model_create_multi / @api.model
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        assert_eq!(
            flags_of("_check_required_computed_currencies").constrains,
            vec!["debit_currency_id", "credit_currency_id"],
        );
        assert_eq!(
            flags_of("_compute_max_date").depends,
            vec!["debit_move_id.date".to_string(), "credit_move_id.date".to_string()],
        );
        assert_eq!(
            flags_of("_compute_company_id").depends,
            vec!["debit_move_id".to_string(), "credit_move_id".to_string()],
        );
        assert!(flags_of("create").create_multi);
        assert!(flags_of("_update_matching_number").model);
        for name in [
            "_prepare_cash_basis_base_line_vals",
            "_prepare_cash_basis_counterpart_base_line_vals",
            "_prepare_cash_basis_tax_line_vals",
            "_prepare_cash_basis_counterpart_tax_line_vals",
            "_get_cash_basis_base_line_grouping_key_from_vals",
            "_get_cash_basis_base_line_grouping_key_from_record",
            "_get_cash_basis_tax_line_grouping_key_from_vals",
            "_get_cash_basis_tax_line_grouping_key_from_record",
        ] {
            assert!(flags_of(name).model, "{name} must be @api.model");
        }
        // `unlink`, `_get_to_update_payments`, `_collect_tax_cash_basis_values`,
        // `_create_tax_cash_basis_moves`, `_get_draft_caba_move_vals` and
        // `_set_draft_caba_move_vals` carry no decorator
        for name in [
            "unlink",
            "_get_to_update_payments",
            "_collect_tax_cash_basis_values",
            "_create_tax_cash_basis_moves",
            "_get_draft_caba_move_vals",
            "_set_draft_caba_move_vals",
        ] {
            let flags = flags_of(name);
            assert!(
                !flags.model && !flags.create_multi && flags.constrains.is_empty() && flags.depends.is_empty(),
                "{name} must have no decorator",
            );
        }
    }
}
