//! Port of `odoo/addons/account/models/account_move.py` lines 1-78
//! (unit account-mdl-account_move): the module-level content of the file —
//! the logger, the hash version, the payment/review selection tables, the
//! move-type reversal map and the two sentinels. The file has no class here:
//! `AccountMove` starts at line 81 and is ported by the units
//! account-mdl-account_move_2..7 in `account_move_2.rs` .. `account_move_7.rs`.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::SelectionSpec;

/// `_logger = logging.getLogger(__name__)` (account_move.py:46). The Python
/// logger has the module path as its name; the port's units of this file log
/// through the `log` crate with this target.
pub const LOGGER_NAME: &str = "odoo.addons.account.models.account_move";

/// `MAX_HASH_VERSION = 4` (account_move.py:49): the newest version of the
/// inalterability hash algorithm. The default `hash_version` of the context
/// when computing the hash (`account_move.py:4753`), and the bound the
/// re-hash loops of `res.company` (`company.py:1210`) stop at.
pub const MAX_HASH_VERSION: i64 = 4;

/// `PAYMENT_STATE_SELECTION` (account_move.py:51): the `payment_state`
/// values of an invoice-like move, in display order.
pub const PAYMENT_STATE_SELECTION: &[(&str, &str)] = &[
    ("not_paid", "Not Paid"),
    ("in_payment", "In Payment"),
    ("paid", "Paid"),
    ("partial", "Partially Paid"),
    ("reversed", "Reversed"),
    ("blocked", "Blocked"),
    ("invoicing_legacy", "Invoicing App Legacy"),
];

/// `REVIEW_STATE_SELECTION` (account_move.py:60): the review states of a
/// move; `account_move.py:320` prepends `no_review` to it for the
/// `review_state` field.
pub const REVIEW_STATE_SELECTION: &[(&str, &str)] = &[
    ("todo", "To Review"),
    ("reviewed", "Reviewed"),
    ("supervised", "Supervised"),
    ("anomaly", "Anomaly"),
];

/// `TYPE_REVERSE_MAP` (account_move.py:67): for each move type, the type its
/// reversal entries have (`_reverse_moves`, `account_move.py:5966`).
pub const TYPE_REVERSE_MAP: &[(&str, &str)] = &[
    ("entry", "entry"),
    ("out_invoice", "out_refund"),
    ("out_refund", "out_invoice"),
    ("in_invoice", "in_refund"),
    ("in_refund", "in_invoice"),
    ("out_receipt", "out_refund"),
    ("in_receipt", "in_refund"),
];

/// `TYPE_REVERSE_MAP[move_type]` (`account_move.py:5966`): the move type the
/// reversal of `move_type` gets. Python raises `KeyError` on an unknown type;
/// the port an internal error.
pub fn type_reverse_map(move_type: &str) -> OdooResult<&'static str> {
    TYPE_REVERSE_MAP
        .iter()
        .find(|(from, _)| *from == move_type)
        .map(|(_, to)| *to)
        .ok_or_else(|| {
            OdooError::internal(format!("KeyError: '{move_type}' is not in TYPE_REVERSE_MAP"))
        })
}

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// A `(value, label)` selection table as the `selection=` parameter of a
/// field (`fields.Selection(selection=[...])`). The fields of this file's
/// classes (`payment_state` at `account_move.py:620`, `review_state` at
/// `account_move.py:320`) build theirs from the constants above.
pub fn selection_static(pairs: &[(&str, &str)]) -> SelectionSpec {
    SelectionSpec::Static(
        pairs
            .iter()
            .map(|(value, label)| (value.to_string(), label.to_string()))
            .collect(),
    )
}

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// `PAYMENT_STATE_SELECTION` as a field's `selection=` (`account_move.py:620`).
pub fn payment_state_selection() -> SelectionSpec {
    selection_static(PAYMENT_STATE_SELECTION)
}

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// `REVIEW_STATE_SELECTION` as a field's `selection=` (a fragment of the
/// `review_state` field, `account_move.py:320` — the field prepends
/// `('no_review', "No Review")` to it).
pub fn review_state_selection() -> SelectionSpec {
    selection_static(REVIEW_STATE_SELECTION)
}

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// `EMPTY = object()` (account_move.py:77): a private sentinel a caller puts
/// in a place where any value, including `None` and `False`, is meaningful.
/// Python compares it by identity (`x is EMPTY`); the port uses this marker
/// value compared with Python equality. Nothing in the Python tree uses it
/// today; kept for the correspondence with the module.
#[allow(non_snake_case)]
pub fn EMPTY() -> Value {
    v!("EMPTY")
}

/// `BYPASS_LOCK_CHECK = object()` (account_move.py:78): the sentinel the
/// writers put in the context
/// (`with_context(bypass_lock_check=BYPASS_LOCK_CHECK)`, e.g.
/// `partner.py:875`) to skip the fiscal lock-date checks of
/// `_check_fiscal_lock_dates` (`account_move.py:3011`:
/// `context.get('bypass_lock_check') is BYPASS_LOCK_CHECK`). Python compares
/// it by identity; the port uses this marker value compared with Python
/// equality.
#[allow(non_snake_case)]
pub fn BYPASS_LOCK_CHECK() -> Value {
    v!("BYPASS_LOCK_CHECK")
}

/// The model classes of this file, in the order of the Python file. The range
/// this unit ports (lines 1-78) declares no class, so the list is empty until
/// the `AccountMove` units (account-mdl-account_move_2..7) add theirs.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    Vec::new()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_max_hash_version() {
        assert_eq!(MAX_HASH_VERSION, 4);
    }

    #[test]
    fn test_payment_state_selection_contents() {
        // the values of the Python list, in order
        assert_eq!(
            PAYMENT_STATE_SELECTION,
            &[
                ("not_paid", "Not Paid"),
                ("in_payment", "In Payment"),
                ("paid", "Paid"),
                ("partial", "Partially Paid"),
                ("reversed", "Reversed"),
                ("blocked", "Blocked"),
                ("invoicing_legacy", "Invoicing App Legacy"),
            ],
        );
        assert_eq!(PAYMENT_STATE_SELECTION.len(), 7);
    }

    #[test]
    fn test_payment_state_selection_as_field_selection() {
        let spec = payment_state_selection();
        let SelectionSpec::Static(pairs) = spec else {
            panic!("payment_state_selection() must be a static selection");
        };
        assert_eq!(pairs.len(), 7);
        assert_eq!(pairs[0], ("not_paid".to_string(), "Not Paid".to_string()));
        assert_eq!(
            pairs[6],
            ("invoicing_legacy".to_string(), "Invoicing App Legacy".to_string())
        );
    }

    #[test]
    fn test_review_state_selection_contents() {
        assert_eq!(
            REVIEW_STATE_SELECTION,
            &[
                ("todo", "To Review"),
                ("reviewed", "Reviewed"),
                ("supervised", "Supervised"),
                ("anomaly", "Anomaly"),
            ],
        );
        assert_eq!(REVIEW_STATE_SELECTION.len(), 4);
        let SelectionSpec::Static(pairs) = review_state_selection() else {
            panic!("review_state_selection() must be a static selection");
        };
        assert_eq!(pairs[0].0, "todo");
    }

    #[test]
    fn test_type_reverse_map_matches_the_python_dict() {
        // every entry of the Python dict, and only those
        assert_eq!(TYPE_REVERSE_MAP.len(), 7);
        for (from, to) in TYPE_REVERSE_MAP {
            assert_eq!(type_reverse_map(from).unwrap(), *to, "{from}");
        }
        // the inverses of the invoice/receipt pairs are symmetric
        assert_eq!(type_reverse_map("entry").unwrap(), "entry");
        assert_eq!(type_reverse_map("out_invoice").unwrap(), "out_refund");
        assert_eq!(type_reverse_map("out_refund").unwrap(), "out_invoice");
        assert_eq!(type_reverse_map("in_invoice").unwrap(), "in_refund");
        assert_eq!(type_reverse_map("in_refund").unwrap(), "in_invoice");
        assert_eq!(type_reverse_map("out_receipt").unwrap(), "out_refund");
        assert_eq!(type_reverse_map("in_receipt").unwrap(), "in_refund");
    }

    #[test]
    fn test_type_reverse_map_unknown_type_is_an_internal_error() {
        // Python: TYPE_REVERSE_MAP['out_of_band'] raises KeyError
        let err = type_reverse_map("out_of_band").unwrap_err();
        assert!(!err.is_user_error());
        assert!(format!("{err}").contains("out_of_band"));
    }

    #[test]
    fn test_sentinels_are_distinct_marker_values() {
        // identity in Python, equality of the marker value in the port
        assert_eq!(EMPTY(), EMPTY());
        assert_eq!(BYPASS_LOCK_CHECK(), BYPASS_LOCK_CHECK());
        assert_ne!(EMPTY(), BYPASS_LOCK_CHECK());
        assert_ne!(BYPASS_LOCK_CHECK(), Value::Bool(false));
        assert_ne!(BYPASS_LOCK_CHECK(), Value::Null);
        assert_ne!(EMPTY(), Value::Bool(true));
    }

    #[test]
    fn test_defs_is_empty_for_this_range() {
        assert!(defs().is_empty());
    }
}
