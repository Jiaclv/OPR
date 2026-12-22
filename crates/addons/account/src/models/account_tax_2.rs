//! Port of `odoo/addons/account/models/account_tax.py` lines 54-1549
//! (unit account-mdl-account_tax_2).
//!
//! The Python file holds two classes: `AccountTaxGroup` (`account.tax.group`,
//! lines 23-51, unit account-mdl-account_tax) and `AccountTax` (`account.tax`,
//! declared at line 54). The range of this unit is the `AccountTax` part: the
//! field declarations (lines 63-217) and every `def` from `_constrains_name`
//! (line 219) to `_turn_base_line_is_refund_flag_off` (lines 1512-1549).
//! The port registers them on the model through a pure extension
//! (`ModelMeta::extending(&["account.tax"])`, see [`model`]), split by theme
//! (the Python order is kept inside each of them):
//! - [`model`]: the `ModelDef` description and the method registration;
//! - [`constrains`]: the `@api.constrains` validations — Python L219-260 and
//!   L522-596;
//! - [`compute`]: the computed / inverse / search helpers of the fields —
//!   Python L283-386, L440-479 and L654-706;
//! - [`name_search`]: the fuzzy name-search rewriting — Python L262-281,
//!   L481-520;
//! - [`crud`]: `_sanitize_vals`, `create` and `write` — Python L598-652;
//! - [`tax_computation`]: the taxes computation engine (the Python mirror of
//!   `account_tax.js`) — Python L713-1392;
//! - [`base_line`]: the `extra_tax_data` import/export/reversal helpers —
//!   Python L1398-1549;
//! - [`tests`]: the tests of the unit.
//!
//! The submodules carry explicit `#[path]` attributes: the unit crate includes
//! this file through a `#[path]` on `mod account_tax_2`, which makes implicit
//! submodule resolution look next to the including file instead of next to
//! this one. With the explicit paths both the unit crate and the real crate
//! (`src/models.rs` doing a plain `pub mod account_tax_2;`) resolve the same
//! files.

#[path = "account_tax_2/model.rs"]
pub mod model;
#[path = "account_tax_2/constrains.rs"]
pub mod constrains;
#[path = "account_tax_2/compute.rs"]
pub mod compute;
#[path = "account_tax_2/name_search.rs"]
pub mod name_search;
#[path = "account_tax_2/crud.rs"]
pub mod crud;
#[path = "account_tax_2/tax_computation.rs"]
pub mod tax_computation;
#[path = "account_tax_2/base_line.rs"]
pub mod base_line;

#[cfg(test)]
#[path = "account_tax_2/tests.rs"]
mod tests;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::SelectionSpec;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

use model::AccountTax;

// ---------------------------------------------------------------------------
// Module constant of `account_tax.py` (lines 16-20). It belongs to unit
// account-mdl-account_tax (lines 1-51), which units cannot reference, so this
// unit keeps a local transcription (the `type_tax_use` field of this range
// uses it).
// INTEGRATION: point this back to `account_tax::TYPE_TAX_USE` once the units
// are merged.
// ---------------------------------------------------------------------------

/// `TYPE_TAX_USE` (account_tax.py:16-20): the values of `type_tax_use`.
pub(crate) const TYPE_TAX_USE: &[(&str, &str)] = &[("sale", "Sales"), ("purchase", "Purchases"), ("none", "None")];

/// `[(value, label), ...]` as the static selection of a field.
pub(crate) fn static_selection(pairs: &[(&str, &str)]) -> SelectionSpec {
    SelectionSpec::Static(
        pairs
            .iter()
            .map(|(value, label)| (value.to_string(), label.to_string()))
            .collect(),
    )
}

// ---------------------------------------------------------------------------
// Shared helpers of this unit. The `call_*` and id helpers mirror the ones of
// unit account-mdl-account_move_5 (`account_move_5.rs`), which units cannot
// reference.
// ---------------------------------------------------------------------------

/// The record ids a dynamic-call argument stands for (an id, a list of ids or
/// a falsy value).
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

/// The ids of a recordset as the `Value` a dynamic call carries (a recordset
/// cannot travel through `call`, contract §14). An empty recordset gives
/// `False`, like a falsy Python recordset; a not-yet-saved record is an error.
pub(crate) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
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

/// `recs.ids` as a (possibly empty) list of id values — Python `recs.ids`
/// (never `False`).
pub(crate) fn ids_value_list(recs: &Records) -> Value {
    Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>())
}

/// The value of a dynamic-call result known to carry a value (`Ret::None`
/// reads as the falsy `False`; a recordset result reads as its ids).
pub(crate) fn call_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => rec_ids_value(&recs).unwrap_or(Value::Bool(false)),
    }
}

/// The recordset of a dynamic-call result that carries one. A value result is
/// read back as ids on ``model`` (the RPC shape of a recordset).
pub(crate) fn call_recs(ret: Ret, model: &Records) -> Records {
    match ret {
        Ret::Records(recs) => recs,
        Ret::None => model.browse(()),
        Ret::Value(value) => model.browse(ids_of_value(&value)),
    }
}

/// The id of a 0/1-record recordset as the value a many2one assignment
/// carries: `False` for the empty recordset (Python `recs.id` is `None`,
/// which a many2one field stores as `False`).
pub(crate) fn single_id_value(recs: &Records) -> Value {
    match recs.ids().first().and_then(Id::as_i64) {
        Some(id) => Value::Int(id),
        None => Value::Bool(false),
    }
}

/// `split_every(n, iterable)` (odoo/tools/misc.py): the items cut into chunks
/// of at most ``n``.
pub(crate) fn split_every<T>(n: usize, items: impl IntoIterator<Item = T>) -> Vec<Vec<T>> {
    let mut chunks = Vec::new();
    let mut current = Vec::new();
    for item in items {
        if current.len() == n {
            chunks.push(std::mem::take(&mut current));
        }
        current.push(item);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// The classes of this unit, in the order of the Python file: the range holds
/// the `AccountTax` extension.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountTax)]
}
