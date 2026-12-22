//! Shared helpers of the `account.move.line` methods ported by this unit
//! (`odoo/addons/account/models/account_move_line.py` L2919-4204): the shapes
//! the dynamic calls carry, the module constants the range uses, and the
//! reconciliation-plan types (`_optimize_reconciliation_plan` /
//! `_prepare_reconciliation_plan` build and consume them internally).

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// Module constants of `account_move_line.py` (and its import of
// `account_move.py`) used by this range. They belong to other units
// (account-mdl-account_move owns `account_move.py:49`), which units cannot
// reference: this unit keeps a local transcription.
// INTEGRATION: point these back to the owners once the units are merged.
// ---------------------------------------------------------------------------

/// `MAX_HASH_VERSION = 4` (account_move.py:49, imported by
/// account_move_line.py:15): the newest version of the inalterability hash
/// algorithm, the default `hash_version` of `_get_integrity_hash_fields`.
pub(crate) const MAX_HASH_VERSION: i64 = 4;

// ---------------------------------------------------------------------------
// Dynamic-call shapes (a recordset cannot travel through `call`, contract §14).
// The conventions are the committed ones of this addon
// (`account_partial_reconcile.rs`, `account_move_3/helpers.rs`).
// ---------------------------------------------------------------------------

/// The ids of a recordset as the `Value` a dynamic call carries. A stored id
/// travels as an `Int`, a record under construction as the `__new_id__`
/// object the ORM itself uses; an empty recordset is falsy (`False`), like in
/// Python. A singleton travels as a bare `Int`, a multi as a list.
pub(crate) fn ids_value(recs: &Records) -> Value {
    match recs.len() {
        0 => Value::Bool(false),
        1 => recs.ids()[0].to_value(),
        _ => Value::from_vec(recs.ids().iter().map(Id::to_value)),
    }
}

/// The record ids a dynamic-call argument stands for (an id, an `__new_id__`
/// object, a list of those, or a falsy value).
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

/// Browse the ids a dynamic-call argument stands for on ``model`` (the
/// counterpart of [`ids_value`]).
pub(crate) fn recs_of_value(value: &Value, model: &Records) -> Records {
    model.browse(ids_of_value(value))
}

/// The value of a dynamic-call result known to carry a value (`Ret::None`
/// reads as the falsy `False`; a recordset result reads as its ids). The
/// `what` parameter names the call for the future error messages; every
/// `Ret` shape carries a value here, so it is kept for readability only.
pub(crate) fn call_value(ret: Ret, _what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(recs) => Ok(ids_value(&recs)),
    }
}

/// The recordset of a dynamic-call result that carries one. A value result is
/// read back as ids on ``model`` (the RPC shape of a recordset).
pub(crate) fn call_recs(ret: Ret, model: &Records) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(model.browse(())),
        Ret::Value(value) => Ok(recs_of_value(&value, model)),
    }
}

/// A float field read through the cache (`aml.balance`): an internal error
/// when the value is not a number, like Python's `TypeError` on `None + x`.
pub(crate) fn val_f64(value: &Value, what: &str) -> OdooResult<f64> {
    value
        .to_f64()
        .ok_or_else(|| OdooError::internal(format!("{what} is not a number ({})", value.py_repr())))
}

/// A command triple as a `Value` (`(code, id, values)`), for the x2many vals.
pub(crate) fn command_triple(code: odoo::value::Command, middle: i64, value: Value) -> Value {
    Value::Tuple(vec![Value::Int(code.code()), Value::Int(middle), value])
}

/// The id of a many2one as the `Value` a `create`/`write` vals dict carries
/// (Python `.id`: `False` when the recordset is empty).
pub(crate) fn m2o_id_value(recs: &Records) -> Value {
    match recs.ids().first() {
        Some(id) => id.to_value(),
        None => Value::Bool(false),
    }
}

// ---------------------------------------------------------------------------
// `res.currency` shorthands (ported by the base addon, called dynamically).
// ---------------------------------------------------------------------------

/// `currency.round(amount)` (res_currency.py): the dynamic call.
pub(crate) async fn currency_round(currency: &Records, amount: f64) -> OdooResult<f64> {
    let ret = currency.call("round", &[Value::from(amount)], &Object::new()).await?;
    val_f64(&call_value(ret, "currency.round")?, "currency.round()")
}

/// `currency.is_zero(amount)` (res_currency.py): the dynamic call.
pub(crate) async fn currency_is_zero(currency: &Records, amount: f64) -> OdooResult<bool> {
    let ret = currency.call("is_zero", &[Value::from(amount)], &Object::new()).await?;
    Ok(call_value(ret, "currency.is_zero")?.is_truthy())
}

// ---------------------------------------------------------------------------
// The aml values dicts (`amls_values_map` / `values_list` of the
// reconciliation machinery): `{'aml': aml, 'amount_residual': ...,
// 'amount_residual_currency': ..., 'parent_state': ...}`. A recordset cannot
// travel inside the dict (contract §14), so `'aml'` carries the ids of the
// recordset ([`ids_value`]).
// ---------------------------------------------------------------------------

/// The `Id` a values dict's `'aml'` entry stands for.
pub(crate) fn values_aml_id(values: &Value) -> OdooResult<Id> {
    let aml = values
        .as_object()
        .and_then(|values| values.get("aml"))
        .ok_or_else(|| OdooError::internal("KeyError: 'aml'"))?;
    Id::from_value(aml).map_err(|_| OdooError::internal("values['aml'] does not carry an id"))
}

/// The aml recordset a values dict stands for (`values['aml']`).
pub(crate) fn values_aml<'a>(values: &Value, model: &'a Records) -> OdooResult<Records> {
    let id = values_aml_id(values)?;
    Ok(model.browse(vec![id]))
}

// ---------------------------------------------------------------------------
// The reconciliation plan (`reconciliation_plan` of `_reconcile_plan` /
// `_optimize_reconciliation_plan`).
//
// Python: a list whose items are either a recordset of amls or another list
// (`process_leaf`: `isinstance(item, models.BaseModel)` else `process_children`).
// A recordset travels through the dynamic calls as its ids ([`ids_value`]), so
// an item is encoded as a list of ids when it is a recordset and as a list of
// encoded items when it is a group.
// ---------------------------------------------------------------------------

/// One item of the input reconciliation plan (Python: a recordset or a nested
/// list of items).
pub(crate) enum PlanItem {
    /// A recordset of amls to reconcile together.
    Amls(Records),
    /// A sub plan, evaluated after its recordsets.
    Group(Vec<PlanItem>),
}

/// One node of the plan built by `_optimize_reconciliation_plan` (Python: the
/// dicts `{'amls': ..., 'aml_ids': ..., 'nodes': [...], 'partials': ...}`).
pub(crate) struct PlanNode {
    /// `'amls'`: the amls to reconcile, sorted and split by currency.
    pub amls: Records,
    /// `'aml_ids'`: the ids of `amls` (a Python set; first-seen order here).
    pub aml_ids: Vec<Id>,
    /// `'nodes'`: the sub-nodes (the per-currency splits).
    pub nodes: Vec<PlanNode>,
    /// `'partials'`: set by `_reconcile_plan_with_sync` once the
    /// `account.partial.reconcile` records are created.
    pub partials: Records,
}

impl PlanNode {
    /// `plan_node.get('amls')`: whether the node carries amls (the check of
    /// `_optimize_reconciliation_plan`).
    pub fn has_amls(&self) -> bool {
        !self.amls.is_empty()
    }
}

fn plan_item_of(recs: &Records, value: &Value) -> OdooResult<PlanItem> {
    match value {
        // a single id: a one-line recordset
        Value::Int(_) | Value::Object(_) => Ok(PlanItem::Amls(recs.model(recs.model_name()).browse(ids_of_value(value)))),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            let items = items
                .as_slice()
                .ok_or_else(|| OdooError::internal("a reconciliation plan item must be a list"))?;
            let scalar = |value: &Value| {
                matches!(value, Value::Int(_) | Value::Object(_) | Value::Bool(_) | Value::Null)
            };
            if items.iter().all(scalar) {
                // the ids of a recordset
                Ok(PlanItem::Amls(recs.model(recs.model_name()).browse(ids_of_value(value))))
            } else {
                // a nested sub plan
                let children = items
                    .iter()
                    .map(|item| plan_item_of(recs, item))
                    .collect::<OdooResult<Vec<_>>>()?;
                Ok(PlanItem::Group(children))
            }
        }
        _ => Err(OdooError::internal(format!(
            "a reconciliation plan item must be a recordset or a list, got {}",
            value.py_repr(),
        ))),
    }
}

/// Decode the `reconciliation_plan` a dynamic call carries
/// (`_reconcile_plan`, `_optimize_reconciliation_plan`).
pub(crate) fn plan_items_of(recs: &Records, value: &Value) -> OdooResult<Vec<PlanItem>> {
    let items = value
        .as_slice()
        .ok_or_else(|| OdooError::internal("the reconciliation plan must be a list"))?;
    items.iter().map(|item| plan_item_of(recs, item)).collect()
}

/// Python `sorted(..., key=lambda aml: (a, b, ...))`: a sort key built as a
/// tuple `Value`, compared with Python's ordering (`Records::sorted_by`).
pub(crate) fn sort_key(values: Vec<Value>) -> Value {
    Value::Tuple(values)
}

/// `values['key']`: an internal error like Python's `KeyError` when the key is
/// missing or the value is not a dict.
pub(crate) fn dict_get<'a>(values: &'a Value, key: &str) -> OdooResult<&'a Value> {
    values
        .as_object()
        .and_then(|values| values.get(key))
        .ok_or_else(|| OdooError::internal(format!("KeyError: '{key}'")))
}

/// `values.get('key')`: `None` when the key is missing.
pub(crate) fn dict_get_opt(values: &Value, key: &str) -> Option<Value> {
    values.as_object().and_then(|values| values.get(key)).cloned()
}

/// `values[i]`: an internal error like Python's `IndexError` when out of range.
pub(crate) fn list_idx(values: &Value, index: usize) -> OdooResult<Value> {
    values
        .as_slice()
        .and_then(|items| items.get(index))
        .cloned()
        .ok_or_else(|| OdooError::internal(format!("IndexError: list index {index} out of range")))
}

/// The key a recordset stands under in the dict-valued context entries and
/// attachment maps of this unit (`exchange_account_per_move`,
/// `id_model2attachments`): a dict keyed by recordsets in Python becomes an
/// object keyed by the id string of the record (the first one; the users pass
/// singletons).
pub(crate) fn record_key(recs: &Records) -> String {
    match recs.ids().first() {
        Some(Id::Db(id)) => id.to_string(),
        Some(id) => id.to_value().py_repr(),
        None => "False".to_string(),
    }
}

/// Encode a [`PlanNode`] as the `Value` a dynamic call carries
/// (`{'amls': ids, 'aml_ids': [...], 'nodes': [...]}` — `'partials'` is not
/// part of the shape `_optimize_reconciliation_plan` returns).
pub(crate) fn plan_node_to_value(node: &PlanNode) -> Value {
    let nodes = node.nodes.iter().map(plan_node_to_value).collect::<Vec<_>>();
    v!({
        "amls": ids_value(&node.amls),
        "aml_ids": Value::from_vec(node.aml_ids.iter().map(Id::to_value)),
        "nodes": Value::from_vec(nodes),
    })
}

/// Decode a [`PlanNode`] from the `Value` a dynamic call carries (the
/// counterpart of [`plan_node_to_value`]; `'partials'` starts empty).
pub(crate) fn plan_node_of(recs: &Records, value: &Value) -> OdooResult<PlanNode> {
    let amls = recs_of_value(dict_get(value, "amls")?, recs);
    let aml_ids = ids_of_value(dict_get(value, "aml_ids")?);
    let mut nodes = Vec::new();
    if let Some(children) = dict_get_opt(value, "nodes") {
        for child in children.as_slice().unwrap_or(&[]) {
            nodes.push(plan_node_of(recs, child)?);
        }
    }
    Ok(PlanNode { amls, aml_ids, nodes, partials: recs.model("account.move.line") })
}
