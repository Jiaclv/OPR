//! Port of `odoo/addons/account/report/account_hash_integrity_templates.py`
//! (22 lines), `report/account_invoice_report.py` (190 lines) and
//! `report/account_stock_valuation_report.py` (193 lines) (unit
//! account-rep-account_hash_integrity_templates): the abstract `report.*`
//! models backing the PDF reports (their `_get_report_values` helpers), the
//! SQL view of the invoices statistics (`account.invoice.report`) and the
//! stock valuation report (`account.stock.valuation.report`).
//!
//! The bodies live in the submodules next to this file: [`hash_integrity`]
//! (`report.account.report_hash_integrity`), [`invoice_report`]
//! (`account.invoice.report`, `report.account.report_invoice` and
//! `report.account.report_invoice_with_payments`) and
//! [`stock_valuation_report`] (`account.stock.valuation.report`).

#[path = "account_hash_integrity_templates/hash_integrity.rs"]
pub mod hash_integrity;
#[path = "account_hash_integrity_templates/invoice_report.rs"]
pub mod invoice_report;
#[path = "account_hash_integrity_templates/stock_valuation_report.rs"]
pub mod stock_valuation_report;
#[cfg(test)]
#[path = "account_hash_integrity_templates/test_fixture.rs"]
pub(crate) mod test_fixture;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::SelectionSpec;
use odoo_orm::prelude::*;

// ---------------------------------------------------------------------------
// The module tables the Python file imports or declares.
// ---------------------------------------------------------------------------

/// The `selection` of `move_type` (account_invoice_report.py:24-31): also the
/// `('move_type', 'in', self._fields['move_type'].get_values(env))` values of
/// the `_table_sql` query.
pub(crate) static MOVE_TYPE_SELECTION: &[(&str, &str)] = &[
    ("out_invoice", "Customer Invoice"),
    ("in_invoice", "Vendor Bill"),
    ("out_refund", "Customer Credit Note"),
    ("in_refund", "Vendor Credit Note"),
    ("out_receipt", "Sales Receipt"),
    ("in_receipt", "Purchase Receipt"),
];

/// `PAYMENT_STATE_SELECTION` (account_move.py:51), which
/// account_invoice_report.py:5 imports for the `payment_state` field — the
/// canonical constant of `crate::models::account_move`.
pub(crate) use crate::models::account_move::PAYMENT_STATE_SELECTION;

/// A `(value, label)` table as the `selection=` parameter of a field.
pub(crate) fn selection_static(pairs: &[(&str, &str)]) -> SelectionSpec {
    SelectionSpec::Static(
        pairs
            .iter()
            .map(|(value, label)| (value.to_string(), label.to_string()))
            .collect(),
    )
}

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// The `move_type` selection values (`self._fields['move_type']
/// .get_values(self.env)`), in declaration order.
pub(crate) fn move_type_values() -> Vec<Value> {
    MOVE_TYPE_SELECTION.iter().map(|(value, _)| Value::from(*value)).collect()
}

// ---------------------------------------------------------------------------
// Helpers shared by the submodules: the dynamic-call plumbing (recordsets
// travel through dynamic calls as ids, contract §13) and the `Ret`
// extraction, in the style of the other account units.
// ---------------------------------------------------------------------------

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(crate) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// `float(value)`: the f64 of a field value (`None` is a `TypeError` in
/// Python; `?` may not convert an `Option` inside a method body).
pub(crate) fn f64_of(value: &Value, what: &str) -> OdooResult<f64> {
    value
        .to_f64()
        .ok_or_else(|| OdooError::internal(format!("{what} is not a float")))
}

/// `int(value)`: the i64 of a field value.
pub(crate) fn i64_of(value: &Value, what: &str) -> OdooResult<i64> {
    value
        .to_i64()
        .ok_or_else(|| OdooError::internal(format!("{what} is not an int")))
}

/// `vals[key]`: the dict entry, with Python's `KeyError` message for a
/// missing key.
pub(crate) fn req_key<'a>(vals: &'a Value, key: &str) -> OdooResult<&'a Value> {
    vals.get(key)
        .ok_or_else(|| OdooError::internal(format!("KeyError: '{key}'")))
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

/// The id of a many2one target as the `Value` a dict entry carries (`False`
/// for an empty recordset, like `record.id` in Python).
pub(crate) fn id_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
    }
}

/// The list item of a `(first, second)` pair a dynamic call returned (Python
/// unpacks tuples; a `Value` carries them as arrays).
pub(crate) fn pair_items(pair: &Value, what: &str) -> OdooResult<(Value, Value)> {
    let items = pair.as_slice().ok_or_else(|| {
        OdooError::internal(format!("{what} did not return a pair"))
    })?;
    let first = items.first().cloned().unwrap_or(Value::Bool(false));
    let second = items.get(1).cloned().unwrap_or(Value::Bool(false));
    Ok((first, second))
}

/// The `Value` of a `Ret` known to carry one (`Ret::None` reads as the falsy
/// `False`; a recordset result is an internal error — the call sites of this
/// unit never return one).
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

/// `currency.is_zero(amount)` on a `res.currency` recordset.
pub(crate) async fn currency_is_zero(currency: &Records, amount: f64) -> OdooResult<bool> {
    Ok(ret_value(
        currency.call("is_zero", &[v!(amount)], &Object::new()).await?,
        "res.currency.is_zero",
    )?
    .is_truthy())
}

/// Add ``amount`` to the entry of ``account_id`` in an id → amount list kept
/// in insertion order (Python's `defaultdict(float)` keyed by account
/// records; a `Value` cannot key by recordsets and the unit crate has no
/// `IndexMap` dependency for id keys).
pub(crate) fn amount_entry_add(amounts: &mut Vec<(i64, f64)>, account_id: i64, amount: f64) {
    if let Some(entry) = amounts.iter_mut().find(|(id, _)| *id == account_id) {
        entry.1 += amount;
    } else {
        amounts.push((account_id, amount));
    }
}

/// The model classes of this unit, in the order of the Python files, for
/// `report.rs` (`all()`).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(hash_integrity::ReportAccountReportHashIntegrity),
        Arc::new(invoice_report::AccountInvoiceReport),
        Arc::new(invoice_report::ReportAccountReportInvoice),
        Arc::new(invoice_report::ReportAccountReportInvoiceWithPayments),
        Arc::new(stock_valuation_report::StockValuationReport),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_classes_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                Some("report.account.report_hash_integrity".to_string()),
                Some("account.invoice.report".to_string()),
                Some("report.account.report_invoice".to_string()),
                Some("report.account.report_invoice_with_payments".to_string()),
                Some("account.stock.valuation.report".to_string()),
            ]
        );
    }

    #[test]
    fn test_module_tables() {
        // the selection tables the Python file declares / imports
        assert_eq!(MOVE_TYPE_SELECTION.len(), 6);
        assert_eq!(MOVE_TYPE_SELECTION[0], ("out_invoice", "Customer Invoice"));
        assert_eq!(PAYMENT_STATE_SELECTION.len(), 7);
        assert_eq!(
            PAYMENT_STATE_SELECTION[6],
            ("invoicing_legacy", "Invoicing App Legacy"),
        );
        // the selection values of `move_type`, in declaration order
        let values: Vec<String> = move_type_values()
            .iter()
            .map(Value::to_string)
            .collect();
        assert_eq!(
            values,
            vec![
                "out_invoice", "in_invoice", "out_refund", "in_refund", "out_receipt", "in_receipt",
            ]
        );
        let selection = selection_static(&[("a", "A")]);
        let odoo_orm::fields::SelectionSpec::Static(pairs) = selection else {
            panic!("a static selection table");
        };
        assert_eq!(pairs, vec![("a".to_string(), "A".to_string())]);
    }
}
