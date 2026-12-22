//! Port of `odoo/addons/account/models/account_move.py` lines 4577-6054
//! (unit account-mdl-account_move_5).
//!
//! The Python file holds a single class, `AccountMove` (`account.move`,
//! line 81); the range of this unit declares no field, it only adds methods
//! to the model. The port registers them on the same model through a pure
//! extension (`ModelMeta::extending(&["account.move"])`, see [`model`]), split
//! by theme (the Python order is kept inside each of them):
//! - [`model`]: the `ModelDef` description and the method registration;
//! - [`quick_edit`]: the quick-edit suggestions — Python L4577-4745;
//! - [`hash`]: the inalterability hash machinery — Python L4747-4967;
//! - [`recurring`]: the recurring entries — Python L4969-5035;
//! - [`edi`]: the document-import / EDI hooks — Python L5037-5157;
//! - [`taxes`]: the aggregated-taxes and early-payment-discount helpers —
//!   Python L5159-5528;
//! - [`display_name`]: `_get_move_display_name` — Python L5530-5568;
//! - [`reconciled`]: the reconciliation helpers — Python L5570-5950;
//! - [`reverse`]: the reversal and unlink-or-reverse machinery — Python
//!   L5952-6054.
//!
//! The submodules carry explicit `#[path]` attributes: the unit crate includes
//! this file through a `#[path]` on `mod account_move_5`, which makes implicit
//! submodule resolution look next to the including file instead of next to
//! this one. With the explicit paths both the unit crate and the real crate
//! (`src/models.rs` doing a plain `pub mod account_move_5;`) resolve the same
//! files.

#[path = "account_move_5/model.rs"]
pub mod model;
#[path = "account_move_5/quick_edit.rs"]
pub mod quick_edit;
#[path = "account_move_5/hash.rs"]
pub mod hash;
#[path = "account_move_5/recurring.rs"]
pub mod recurring;
#[path = "account_move_5/edi.rs"]
pub mod edi;
#[path = "account_move_5/taxes.rs"]
pub mod taxes;
#[path = "account_move_5/display_name.rs"]
pub mod display_name;
#[path = "account_move_5/reconciled.rs"]
pub mod reconciled;
#[path = "account_move_5/reverse.rs"]
pub mod reverse;

#[cfg(test)]
#[path = "account_move_5/tests.rs"]
mod tests;

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// Module constants of `account_move.py` (lines 49 and 67). They belong to unit
// account-mdl-account_move (`account_move.rs`), which owns lines 1-78; units
// cannot reference each other, so this unit keeps a local transcription.
// INTEGRATION: point these back to `account_move::MAX_HASH_VERSION` /
// `account_move::type_reverse_map()` once the units are merged.
// ---------------------------------------------------------------------------

/// `_logger = logging.getLogger(__name__)` (account_move.py:46). The Python
/// logger has the module path as its name; the port's units of this file log
/// through the `log` crate with this target.
/// INTEGRATION: point this back to `account_move::LOGGER_NAME` once the units
/// are merged.
pub(crate) const LOGGER_NAME: &str = "odoo.addons.account.models.account_move";

/// `MAX_HASH_VERSION = 4` (account_move.py:49): the default `hash_version` of
/// the context when computing the integrity hashes (`account_move.py:4753`,
/// `account_move.py:4939`).
pub(crate) const MAX_HASH_VERSION: i64 = 4;

/// `TYPE_REVERSE_MAP[move_type]` (`account_move.py:5966`): the move type the
/// reversal of `move_type` gets (`_reverse_moves`). Python raises `KeyError`
/// on an unknown type; the port an internal error.
pub(crate) fn type_reverse_map(move_type: &str) -> OdooResult<&'static str> {
    const TYPE_REVERSE_MAP: &[(&str, &str)] = &[
        ("entry", "entry"),
        ("out_invoice", "out_refund"),
        ("out_refund", "out_invoice"),
        ("in_invoice", "in_refund"),
        ("in_refund", "in_invoice"),
        ("out_receipt", "out_refund"),
        ("in_receipt", "in_refund"),
    ];
    TYPE_REVERSE_MAP
        .iter()
        .find(|(from, _)| *from == move_type)
        .map(|(_, to)| *to)
        .ok_or_else(|| OdooError::internal(format!("KeyError: '{move_type}' is not in TYPE_REVERSE_MAP")))
}

// ---------------------------------------------------------------------------
// Shared helpers of this unit. The `call_*` and id helpers mirror the ones of
// unit account-mdl-account_move_2 (`account_move_2/helpers.rs`), which units
// cannot reference.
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

/// The canonical JSON of an object, with sorted keys and Python's
/// `ensure_ascii=True` escaping — the port's stand-in for a Python
/// `frozendict` key or a `json.dumps(values, sort_keys=True,
/// ensure_ascii=True, indent=None, separators=(',', ':'))` payload.
///
/// Python dicts compare/hash order-independently and `json.dumps(sort_keys)`
/// orders the keys lexicographically; the port renders every nested object
/// with sorted keys too, so equal values give equal strings.
pub(crate) fn dumps_sorted_ascii(value: &Value) -> String {
    let mut out = String::new();
    write_sorted_ascii(value, &mut out);
    out
}

/// The canonical JSON key of a grouping dict (a Python `frozendict` key).
pub(crate) fn grouping_key(grouping: &Object) -> String {
    dumps_sorted_ascii(&Value::Object(grouping.clone()))
}

fn write_sorted_ascii(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Int(i) => out.push_str(&i.to_string()),
        // Python json.dumps: floats via repr (`1.0`), non-finite as constants
        Value::Float(x) => {
            if x.is_nan() {
                out.push_str("NaN");
            } else if x.is_infinite() {
                out.push_str(if *x > 0.0 { "Infinity" } else { "-Infinity" });
            } else {
                out.push_str(&odoo::value::py_float_repr(*x));
            }
        }
        Value::Str(s) => write_json_str(s, out),
        // like Python json.dumps, which raises on bytes and dates
        Value::Binary(_) | Value::Date(_) | Value::Datetime(_) | Value::Timedelta(_) => {
            out.push_str(&format!("\"<unserializable {}>\"", value.type_name()));
        }
        Value::Array(items) | Value::Tuple(items) => {
            // a list keeps its order; only the object keys are sorted
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_sorted_ascii(item, out);
            }
            out.push(']');
        }
        Value::Object(o) => {
            // sort_keys=True: the keys in lexicographic order
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            out.push('{');
            for (i, key) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json_str(key, out);
                out.push(':');
                write_sorted_ascii(&o[key.as_str()], out);
            }
            out.push('}');
        }
    }
}

fn write_json_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{0c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            // ensure_ascii=True: every non-ASCII character is escaped (astral
            // characters as a UTF-16 surrogate pair), like Python's json.dumps
            c if (c as u32) > 0x7e => match c as u32 {
                0x10000..=0x10FFFF => {
                    let v = c as u32 - 0x10000;
                    let high = 0xD800 + (v >> 10);
                    let low = 0xDC00 + (v & 0x3FF);
                    out.push_str(&format!("\\u{:04x}\\u{:04x}", high, low));
                }
                _ => out.push_str(&format!("\\u{:04x}", c as u32)),
            },
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `textwrap.shorten(text, width=50)` (the `shorten` import of
/// account_move.py): the text truncated to ``width`` characters, whitespace
/// collapsed, the tail replaced by the default placeholder ` [...]`.
pub(crate) fn shorten_text(text: &str, width: usize) -> String {
    let placeholder = " [...]";
    // textwrap wraps on whitespace and joins the kept pieces with one space
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= width {
        return collapsed;
    }
    let mut kept = String::new();
    for word in collapsed.split(' ') {
        let candidate = if kept.is_empty() { word.to_string() } else { format!("{kept} {word}") };
        if candidate.chars().count() + placeholder.chars().count() > width {
            break;
        }
        kept = candidate;
    }
    format!("{kept}{placeholder}")
}

/// `sha256(...).hexdigest()` (account_move.py:4964) — the digest of the
/// integrity hash. The `sha2` crate is not in the crate's dependency list
/// yet; the integrator adds `sha2 = "0.10"` and replaces this body with
/// `Ok(format!("{:x}", sha2::Sha256::digest(input.as_bytes())))`.
#[allow(unused_variables)]
pub(crate) fn sha256_hex(input: &str) -> OdooResult<String> {
    todo!("TODO(port): account_move.py:4964 hashlib.sha256 needs the sha2 crate (missing from the crate dependencies)")
}
