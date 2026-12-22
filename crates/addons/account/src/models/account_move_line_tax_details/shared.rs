//! Shared helpers of this unit (`account_move_line_tax_details.rs` +
//! `account_move_send.py`, unit account-mdl-account_move_line_tax_details):
//! the dynamic-call shorthands and the stand-ins for the Python dicts keyed
//! by `account.move` recordsets (`moves_data`, `invoices_data`).

use odoo::prelude::*;

use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

/// `_logger = logging.getLogger(__name__)` (account_move_send.py:12). The
/// Python logger has the module path as its name; the port logs through the
/// `log` crate with this target.
pub(crate) const LOGGER_NAME: &str = "odoo.addons.account.models.account_move_send";

// ---------------------------------------------------------------------------
// Dynamic-call shorthands (the conventions between the models).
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

/// The id of a many2one as the `Value` a `create`/`write` vals dict or a
/// keyword argument carries (Python `.id`: `False` when empty, `None` in a
/// keyword — the port keeps the `False` of the vals convention).
pub(crate) fn m2o_id_value(recs: &Records) -> Value {
    match recs.ids().first() {
        Some(id) => id.to_value(),
        None => Value::Bool(false),
    }
}

/// `rec._origin.id`: the database id of a saved record, or the origin id of a
/// record under construction (`NewId.origin`); `None` when there is neither.
pub(crate) fn origin_id_of(recs: &Records) -> Option<i64> {
    match recs.ids().first() {
        Some(Id::Db(id)) => Some(*id),
        Some(Id::New(new_id)) => new_id.origin(),
        None => None,
    }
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

/// The value of a dynamic-call result that may be Python `None`: `Ret::None`
/// reads back as `Value::Null` (Python `None`), unlike [`call_value`].
pub(crate) fn call_optional_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Null,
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

/// The record ids of a dynamic-call result that carries a recordset
/// (`Ret::None` reads as the falsy `False`).
pub(crate) fn call_ids(ret: Ret) -> Value {
    match ret {
        Ret::Records(recs) => rec_ids_value(&recs).unwrap_or(Value::Bool(false)),
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
    }
}

/// The value of a dynamic-call result that must carry one (Python would have
/// raised on the other shapes).
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// Browse a recordset argument of ``model_name`` from the `Value` a dynamic
/// call carries (`False`/empty list → the empty recordset, like Python's
/// falsy recordset arguments).
pub(crate) fn browse_arg<'a>(recs: &'a Records, model_name: &str, value: &Value) -> Records {
    recs.model(model_name).browse(ids_of_value(value))
}

// ---------------------------------------------------------------------------
// `MovesData`: the Python dicts keyed by `account.move` recordsets
// (`moves_data`, `invoices_data`, `to_send_mail`, ...).
// ---------------------------------------------------------------------------

/// Python's `moves_data` / `invoices_data` dicts of
/// `account_move_send.py`: `{move: {...}}`, keyed by `account.move`
/// recordsets, iterated in insertion order (a Python `dict`).
///
/// Python compares recordsets by their id *sets* (`move == move.sudo()`), so
/// the keys here match on (model name, ids) only — the environment of the
/// stored key record is irrelevant, exactly like `moves_data[move]` finds the
/// `move.sudo()` key of `_generate_and_send_invoices`.
///
/// Through a dynamic call the dict travels as a list of `(move_ids, vals)`
/// pairs — `[[4, {...}], [7, {...}]]` — built by [`MovesData::to_value`] and
/// parsed by [`MovesData::from_value`] (see the status file, Deviations).
pub(crate) struct MovesData {
    entries: Vec<(Records, Object)>,
}

impl MovesData {
    /// `{}`.
    pub fn new() -> MovesData {
        MovesData { entries: Vec::new() }
    }

    /// The dict comprehension `{move.sudo(): {**settings} for move in moves}`:
    /// one entry per record of ``moves``, in order. Only the tests of this
    /// unit build a `MovesData` with it (the async bodies need their own
    /// loops), the send-wizard units may use it once integrated.
    #[allow(dead_code)]
    pub fn from_moves(
        moves: &Records,
        mut settings: impl FnMut(&Records) -> OdooResult<Object>,
    ) -> OdooResult<MovesData> {
        let mut data = MovesData::new();
        for record in moves.iter() {
            let vals = settings(&record)?;
            data.insert(record, vals);
        }
        Ok(data)
    }

    /// Parse the dynamic-call form (a list of `(move_ids, vals)` pairs); the
    /// moves are browsed on ``model`` with the caller's environment.
    pub fn from_value(value: &Value, model: &Records) -> OdooResult<MovesData> {
        let mut data = MovesData::new();
        let items = value
            .as_slice()
            .ok_or_else(|| OdooError::internal("moves_data must be a list of (move_ids, vals) pairs"))?;
        for item in items {
            let parts = item.as_slice().filter(|parts| parts.len() == 2).ok_or_else(|| {
                OdooError::internal("moves_data must be a list of (move_ids, vals) pairs")
            })?;
            let record = model.browse(ids_of_value(&parts[0]));
            let vals = Object::from_value(&parts[1])?;
            data.entries.push((record, vals));
        }
        Ok(data)
    }

    /// The dynamic-call form (a list of `(move_ids, vals)` pairs); a
    /// not-yet-saved move is an error, like every recordset through a call.
    pub fn to_value(&self) -> OdooResult<Value> {
        let mut items = Vec::with_capacity(self.entries.len());
        for (record, vals) in &self.entries {
            items.push(Value::from_vec(vec![rec_ids_value(record)?, Value::Object(vals.clone())]));
        }
        Ok(Value::from_vec(items))
    }

    /// `moves_data[move]` — Python raises `KeyError` on a missing key; the
    /// port an internal error naming ``what``.
    pub fn get_or_err(&self, record: &Records, what: &str) -> OdooResult<&Object> {
        self.get(record).ok_or_else(|| {
            OdooError::internal(format!("KeyError: move {} of {what}", record.ids().iter().map(|id| id.to_value().py_repr()).collect::<Vec<_>>().join(", ")))
        })
    }

    /// The mutable vals of ``record`` (`moves_data[move]`, `KeyError` on a
    /// missing key).
    pub fn get_mut_or_err(&mut self, record: &Records, what: &str) -> OdooResult<&mut Object> {
        let index = self
            .index_of(record)
            .ok_or_else(|| OdooError::internal(format!("KeyError: move of {what}")))?;
        Ok(&mut self.entries[index].1)
    }

    /// `moves_data.get(move)`.
    pub fn get(&self, record: &Records) -> Option<&Object> {
        self.index_of(record).map(|index| &self.entries[index].1)
    }

    /// The mutable vals of ``record``, when present (`moves_data.get(move)`).
    /// Only the tests of this unit read it.
    #[allow(dead_code)]
    pub fn get_mut(&mut self, record: &Records) -> Option<&mut Object> {
        match self.index_of(record) {
            Some(index) => Some(&mut self.entries[index].1),
            None => None,
        }
    }

    /// The index of the entry keyed by ``record`` (model name and ids, like
    /// Python's recordset equality).
    pub fn index_of(&self, record: &Records) -> Option<usize> {
        self.entries
            .iter()
            .position(|(key, _)| key.model_name() == record.model_name() && key.ids() == record.ids())
    }

    /// `moves_data[move] = vals` — an existing key keeps its position and gets
    /// the new value, like a Python dict.
    pub fn insert(&mut self, record: Records, vals: Object) {
        match self.index_of(&record) {
            Some(index) => self.entries[index].1 = vals,
            None => self.entries.push((record, vals)),
        }
    }

    /// `for move, move_data in moves_data.items()`.
    pub fn iter(&self) -> impl Iterator<Item = (&Records, &Object)> {
        self.entries.iter().map(|(record, vals)| (record, vals))
    }

    /// The mutable entries, in order (`for move, move_data in
    /// moves_data.items(): move_data[...] = ...`).
    pub fn entries_mut(&mut self) -> &mut [(Records, Object)] {
        &mut self.entries
    }

    /// The mutable entry at ``index`` (`(move, move_data)` of `.items()`).
    pub fn entry_mut(&mut self, index: usize) -> &mut (Records, Object) {
        &mut self.entries[index]
    }

    /// The entry at ``index`` (read-only).
    pub fn entry(&self, index: usize) -> &(Records, Object) {
        &self.entries[index]
    }

    /// Write the entries of ``other`` back into ``self`` (the dynamic-call
    /// convention of the mutating methods: the override runs on a copy, the
    /// caller merges the copy back). Existing keys are replaced in place,
    /// new keys are appended.
    pub fn merge(&mut self, other: &MovesData) {
        for (record, vals) in other.iter() {
            match self.index_of(record) {
                Some(index) => self.entries[index].1 = vals.clone(),
                None => self.entries.push((record.clone(), vals.clone())),
            }
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// `not moves_data` (an empty dict is falsy). Only the tests of this unit
    /// and, once integrated, the send-wizard units read it.
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The dict comprehension keeping the entries at ``selection`` (the
    /// subsets of `_generate_invoice_documents`), in the order of ``selection``.
    pub fn subset(&self, selection: &[usize]) -> OdooResult<MovesData> {
        let mut data = MovesData::new();
        for &index in selection {
            let (record, vals) = &self.entries[index];
            data.entries.push((record.clone(), vals.clone()));
        }
        Ok(data)
    }

    /// The dynamic-call form of the subset at ``selection``, for the calls
    /// other units may override.
    pub fn subset_value(&self, selection: &[usize]) -> OdooResult<Value> {
        self.subset(selection)?.to_value()
    }
}

impl Default for MovesData {
    fn default() -> MovesData {
        MovesData::new()
    }
}

// ---------------------------------------------------------------------------
// Helpers around the small Python idioms of `account_move_send.py`.
// ---------------------------------------------------------------------------

/// `'x' in list_value` — the membership test of Python lists.
pub(crate) fn value_list_contains(list: &Value, item: &Value) -> bool {
    list.as_slice().is_some_and(|items| items.iter().any(|element| element.py_eq(item)))
}

/// `grouped[key].append(value)` on a Python `defaultdict(list)` keyed by
/// integers, iterated in insertion order.
pub(crate) type IntGroups = Vec<(i64, Vec<Value>)>;

/// Append ``value`` to the group of ``key``, creating the group when missing.
pub(crate) fn push_group(groups: &mut IntGroups, key: i64, value: Value) {
    match groups.iter_mut().find(|(group_key, _)| *group_key == key) {
        Some((_, values)) => values.push(value),
        None => groups.push((key, vec![value])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_value_list_contains_uses_python_equality() {
        let list = v!(["email", "post"]);
        assert!(value_list_contains(&list, &v!("email")));
        assert!(!value_list_contains(&list, &v!("edi")));
        // an empty list and a non-list contain nothing
        assert!(!value_list_contains(&v!([]), &v!("email")));
        assert!(!value_list_contains(&Value::Bool(false), &v!("email")));
    }

    #[test]
    fn test_push_group_keeps_insertion_order_and_groups() {
        let mut groups: IntGroups = Vec::new();
        push_group(&mut groups, 2, v!(7));
        push_group(&mut groups, 1, v!(3));
        push_group(&mut groups, 2, v!(9));
        assert_eq!(groups, vec![(2, vec![v!(7), v!(9)]), (1, vec![v!(3)])]);
    }
}
