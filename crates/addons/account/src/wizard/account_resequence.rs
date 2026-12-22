//! Port of the wizard files of `odoo/addons/account/wizard` (unit
//! account-wiz-account_resequence), one Rust module per Python file:
//!
//! - [`resequence`]: `account_resequence.py` — `AccountResequenceWizard`
//!   (`account.resequence.wizard`), the wizard that renumbers journal entries;
//! - [`secure_entries`]: `account_secure_entries_wizard.py` —
//!   `AccountSecureEntriesWizard` (`account.secure.entries.wizard`), the
//!   wizard that hashes the posted entries of a company up to a date;
//! - [`validate_move`]: `account_validate_account_move.py` —
//!   `ValidateAccountMove` (`validate.account.move`), the posting wizard of
//!   the account dashboard;
//! - [`accrued_orders`]: `accrued_orders.py` — the module-level `ellipsis`
//!   helper and `AccountAccruedOrdersWizard`
//!   (`account.accrued.orders.wizard`), the accrual-entry wizard overridden by
//!   purchase and sale;
//! - [`document_layout`]: `base_document_layout.py` — `BaseDocumentLayout`
//!   (an extension of `base.document.layout`), the company document layout
//!   wizard extended with the invoice preview;
//! - [`partner_merge`]: `base_partner_merge.py` —
//!   `BasePartnerMergeAutomaticWizard` (an extension of
//!   `base.partner.merge.automatic.wizard`);
//! - [`setup_wizards`]: `setup_wizards.py` — `AccountFinancialYearOp`
//!   (`account.financial.year.op`) and `AccountSetupBankManualConfig`
//!   (`account.setup.bank.manual.config`).
//!
//! The methods of one model are registered on the model class (the other
//! addons override them), so the wizard's own methods call each other through
//! `recs.call(...)`, like Python's `self.method(...)` walks the MRO. The
//! values travelling through those calls follow the port's serialization
//! contract (a `Records` cannot travel inside a `Value`): recordset arguments
//! and results travel as ids (an empty recordset gives `False`), which the
//! [`rec_ids_value`] / [`ids_of_value`] helpers convert.

#[cfg(test)]
#[path = "account_resequence/tests.rs"]
mod tests;
#[path = "account_resequence/accrued_orders.rs"]
mod accrued_orders;
#[path = "account_resequence/document_layout.rs"]
mod document_layout;
#[path = "account_resequence/partner_merge.rs"]
mod partner_merge;
#[path = "account_resequence/resequence.rs"]
mod resequence;
#[path = "account_resequence/secure_entries.rs"]
mod secure_entries;
#[path = "account_resequence/setup_wizards.rs"]
mod setup_wizards;
#[path = "account_resequence/validate_move.rs"]
mod validate_move;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// Shared helpers of the submodules.
// ---------------------------------------------------------------------------

/// The value of a `Ret`, for the dispatched calls that return one.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The object of a `Ret`, for the dispatched calls that return one (`Ret::None`
/// reads as the empty dict).
pub(crate) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret {
        Ret::Value(value) => Ok(value.as_object().cloned().unwrap_or_default()),
        Ret::None => Ok(Object::new()),
        _ => Err(OdooError::internal(format!("{what} did not return a dict"))),
    }
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, the RPC convention of the dynamic calls; a
/// not-yet-saved record is an error).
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

/// The ids of a dynamic-call result known to carry a recordset, browsed on
/// ``model`` (the RPC shape of a recordset).
pub(crate) fn call_recs(ret: Ret, model: &Records) -> Records {
    match ret {
        Ret::Records(recs) => recs,
        Ret::None => model.browse(()),
        Ret::Value(value) => model.browse(ids_of_value(&value)),
    }
}

/// Python `.ids`: the database ids of a recordset, as the `Value`s a command
/// triple or a domain carries.
pub(crate) fn ids_list_value_of(recs: &Records) -> Vec<Value> {
    recs.ids().iter().filter_map(|id| id.as_i64().map(Value::Int)).collect()
}

/// The id of a many2one as the `Value` a `create`/`write` vals dict or a field
/// assignment carries (Python `.id`: `False` when the recordset is empty).
pub(crate) fn m2o_id_value(recs: &Records) -> Value {
    match recs.ids().first() {
        Some(id) => id.to_value(),
        None => Value::Bool(false),
    }
}

/// `Command.set(ids)` (orm/commands.py): the command triple `(6, 0, ids)`.
pub(crate) fn command_set(ids: Vec<i64>) -> Value {
    Value::Tuple(vec![v!(6), v!(0), Value::from_vec(ids)])
}

/// `Command.link(id)` (orm/commands.py): the command triple `(4, id, 0)`.
pub(crate) fn command_link(id: i64) -> Value {
    Value::Tuple(vec![v!(4), v!(id), v!(0)])
}

/// `Command.create(vals)` (orm/commands.py): the command triple `(0, 0, vals)`.
pub(crate) fn command_create(vals: &Object) -> Value {
    Value::Tuple(vec![v!(0), v!(0), Value::Object(vals.clone())])
}

/// Python `a or b`.
pub(crate) fn py_or(a: &Value, b: &Value) -> Value {
    if a.is_truthy() {
        a.clone()
    } else {
        b.clone()
    }
}

/// The single id of a many2one value (`False` when falsy): the `Value` a
/// `create`/`write` vals dict carries for `some_record.id`.
pub(crate) fn m2o_value_id(value: &Value) -> Value {
    match value.as_i64() {
        Some(id) => Value::Int(id),
        None => Value::Bool(false),
    }
}

/// The dict key the JSON dicts keyed by moves carry (`str(move.id)`; the
/// `Value` object keys are strings).
pub(crate) fn id_key(id: &Id) -> String {
    id.to_value().to_string()
}

/// Parse a JSON text into a `Value` (Python `json.loads`).
pub(crate) fn json_loads(text: &str) -> OdooResult<Value> {
    let json: serde_json::Value = serde_json::from_str(text)
        .map_err(|err| OdooError::internal(format!("json.loads: {err}")))?;
    Ok(Value::from_json(json))
}

/// Serialize a `Value` to a JSON text (Python `json.dumps`).
pub(crate) fn json_dumps(value: &Value) -> OdooResult<String> {
    serde_json::to_string(&value.to_json())
        .map_err(|err| OdooError::internal(format!("json.dumps: {err}")))
}

/// `str.format(format, **values)` for the sequence templates: the placeholders
/// `{name}` and `{name:0{length}d}` / `{name:0Nd}` / `{name:Nd}` / `{name:Ns}`
/// the sequence formats are built from (`_get_sequence_format_param` joins the
/// placeholders `{prefix1}`, `{seq:0{seq_length}d}`, ... with no literal text
/// and no `{{`/`}}` escapes). A shape outside that subset is an error, like a
/// `KeyError`/`ValueError` of `str.format` in Python.
pub(crate) fn py_format_str(format: &str, values: &Object) -> OdooResult<String> {
    let mut out = String::new();
    let mut chars = format.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '{' {
            out.push(ch);
            continue;
        }
        // `{...}`: the whole group, honoring the nested `{key}` of a spec
        // like `{seq:0{seq_length}d}`
        let mut group = String::new();
        let mut depth = 1usize;
        for inner in chars.by_ref() {
            if inner == '{' {
                depth += 1;
            } else if inner == '}' {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            group.push(inner);
        }
        if depth != 0 {
            return Err(OdooError::internal("str.format: single '{' encountered"));
        }
        let (field, spec) = match group.split_once(':') {
            Some((field, spec)) => (field.to_string(), spec.to_string()),
            None => (group, String::new()),
        };
        // The spec may nest `{key}` (e.g. `0{seq_length}d`).
        let mut resolved_spec = String::new();
        let mut spec_chars = spec.chars().peekable();
        while let Some(spec_ch) = spec_chars.next() {
            if spec_ch != '{' {
                resolved_spec.push(spec_ch);
                continue;
            }
            let mut key = String::new();
            for inner in spec_chars.by_ref() {
                if inner == '}' {
                    break;
                }
                key.push(inner);
            }
            let width = values
                .get(&key)
                .and_then(Value::as_i64)
                .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))?;
            resolved_spec.push_str(&width.to_string());
        }
        let value = values
            .get(&field)
            .ok_or_else(|| OdooError::internal(format!("KeyError: {field:?}")))?;
        match resolved_spec.strip_suffix('d') {
            // `{value:0Nd}` — a zero-padded integer (`{seq:0{seq_length}d}`)
            Some(width) if resolved_spec.starts_with('0') => {
                let number = value
                    .as_i64()
                    .ok_or_else(|| OdooError::internal(format!("str.format: {field:?} is not an int")))?;
                let width = usize::from_str_radix(width, 10)
                    .map_err(|err| OdooError::internal(format!("str.format: bad width in {resolved_spec:?}: {err}")))?;
                out.push_str(&format!("{:0width$}", number, width = width));
            }
            Some(width) => {
                // `{value:Nd}` — a space-padded integer
                let number = value
                    .as_i64()
                    .ok_or_else(|| OdooError::internal(format!("str.format: {field:?} is not an int")))?;
                let width = usize::from_str_radix(width, 10)
                    .map_err(|err| OdooError::internal(format!("str.format: bad width in {resolved_spec:?}: {err}")))?;
                out.push_str(&format!("{:width$}", number, width = width));
            }
            None if resolved_spec.is_empty() => out.push_str(&value.to_string()),
            // `{value:...}` — any other spec (e.g. a string alignment) is not
            // produced by the sequence formats
            None => {
                return Err(OdooError::internal(format!(
                    "str.format: unsupported format spec {resolved_spec:?} for {field:?}"
                )));
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// `defs()`: the classes of the unit files, in the order of the Python files.
// ---------------------------------------------------------------------------

/// The model classes of the unit, for `wizard::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(resequence::defs());
    all.extend(secure_entries::defs());
    all.extend(validate_move::defs());
    all.extend(accrued_orders::defs());
    all.extend(document_layout::defs());
    all.extend(partner_merge::defs());
    all.extend(setup_wizards::defs());
    all
}
