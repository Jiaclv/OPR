//! Port of `odoo/addons/account/models/account_move.py` lines 81-1581
//! (unit account-mdl-account_move_2).
//!
//! This file is the *defining* part of `AccountMove`: it declares the
//! `ModelDef` of `account.move` (`ModelMeta::new("account.move")` + meta
//! attributes + every field + the methods whose `def` lies in lines 81-1581).
//! The methods whose `def` is after line 1581 belong to the units
//! account-mdl-account_move_3 ... account-mdl-account_move_7, which register
//! them on the same model through `ModelMeta::extending(&["account.move"])`.
//!
//! Submodules, by theme (the Python order is kept inside each of them):
//! - [`model`]: the `ModelDef` description (meta, fields, method registration);
//! - [`helpers`]: small shared helpers used by the compute methods;
//! - [`compute_sequence`]: the journal-entry computes (number/sequence,
//!   journal, company, date, sent state) — Python L848-1053;
//! - [`compute_invoice`]: the invoice computes (partner, fiscal position,
//!   bank, terms, currency) — Python L1055-1203;
//! - [`compute_amounts`]: the amount / payment-state / needed-terms computes —
//!   Python L1212-1500;
//! - [`compute_widgets`]: the payment-widget and display computes —
//!   Python L1501-1581;
//! - [`sql_computes`]: the `compute_sql=` methods of the Python file.

// The submodules carry explicit `#[path]` attributes: the unit crate includes
// this file through a `#[path]` on `mod account_move_2`, which makes implicit
// submodule resolution look next to the including file instead of next to this
// one. With the explicit paths both the unit crate and the real crate
// (`src/models.rs` doing a plain `pub mod account_move_2;`) resolve the same
// files.
#[path = "account_move_2/model.rs"]
pub mod model;
#[path = "account_move_2/helpers.rs"]
pub mod helpers;
#[path = "account_move_2/compute_sequence.rs"]
pub mod compute_sequence;
#[path = "account_move_2/compute_invoice.rs"]
pub mod compute_invoice;
#[path = "account_move_2/compute_amounts.rs"]
pub mod compute_amounts;
#[path = "account_move_2/compute_widgets.rs"]
pub mod compute_widgets;
#[path = "account_move_2/sql_computes.rs"]
pub mod sql_computes;

#[cfg(test)]
#[path = "account_move_2/tests.rs"]
mod tests;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;

// ---------------------------------------------------------------------------
// Module constants of `account_move.py` (lines 51-65). They belong to unit
// account-mdl-account_move (`account_move.rs`), which owns lines 1-78; units
// cannot reference each other, so this unit keeps a local transcription.
// INTEGRATION: point these back to `account_move::PAYMENT_STATE_SELECTION` /
// `account_move::REVIEW_STATE_SELECTION` once the units are merged.
// ---------------------------------------------------------------------------

/// `PAYMENT_STATE_SELECTION` (account_move.py:51): the selection of the
/// `payment_state` and `status_in_payment` fields.
pub const PAYMENT_STATE_SELECTION: [(&str, &str); 7] = [
    ("not_paid", "Not Paid"),
    ("in_payment", "In Payment"),
    ("paid", "Paid"),
    ("partial", "Partially Paid"),
    ("reversed", "Reversed"),
    ("blocked", "Blocked"),
    ("invoicing_legacy", "Invoicing App Legacy"),
];

/// `REVIEW_STATE_SELECTION` (account_move.py:60): the selection shared by the
/// `review_state` field of `account.move`.
pub const REVIEW_STATE_SELECTION: [(&str, &str); 4] = [
    ("todo", "To Review"),
    ("reviewed", "Reviewed"),
    ("supervised", "Supervised"),
    ("anomaly", "Anomaly"),
];

/// The class-level database indexes of `AccountMove` (`models.Index` /
/// `models.UniqueIndex` class attributes, account_move.py:824-836). The
/// composed model class of the port only collects the SQL *constraints*
/// (`ModelMeta::sql_constraints`, `model_classes.rs::collect_table_objects`);
/// indexes declared as class attributes have no registration path yet. They
/// are kept here as data, in the order of the Python file, for the integrator
/// to wire into the schema machinery.
///
/// INTEGRATION: register these with the schema setup once `ModelMeta` (or
/// `collect_table_objects`) carries index table objects.
pub const CLASS_INDEXES: &[(&str, &str, bool)] = &[
    // (name, definition, unique)
    (
        "_checked_idx",
        "(journal_id) WHERE (review_state IN ('todo', 'anomaly'))",
        false,
    ),
    ("_payment_idx", "(journal_id, state, payment_state, move_type, date)", false),
    // `_unique_name` is a `models.UniqueIndex` carrying the violation message
    // "Another entry with the same name already exists."
    (
        "_unique_name",
        "(name, journal_id) WHERE (state = 'posted'AND name != '/')",
        true,
    ),
    ("_journal_id_date_idx", "(journal_id, date)", false),
    ("_journal_id_company_id_idx", "(journal_id, company_id, date)", false),
    // used in <account.journal>._query_has_sequence_holes
    (
        "_made_gaps",
        "(journal_id, state, payment_state, move_type, date) WHERE (made_sequence_gap IS TRUE)",
        false,
    ),
    (
        "_duplicate_bills_idx",
        "(ref) WHERE (move_type IN ('in_invoice', 'in_refund', 'in_receipt'))",
        false,
    ),
    (
        "_duplicate_invoices_idx",
        "(commercial_partner_id, invoice_date) WHERE (move_type IN ('out_invoice', 'out_refund', 'out_receipt', 'in_invoice', 'in_refund', 'in_receipt'))",
        false,
    ),
    (
        "_account_move_sanitize_payment_ref_idx",
        "USING hash (regexp_replace(COALESCE(payment_reference, ref, ''), '[^a-zA-Z0-9]', '', 'g'))",
        false,
    ),
];

/// The violation message of the `_unique_name` unique index
/// (account_move.py:826-829), kept next to [`CLASS_INDEXES`].
pub const UNIQUE_NAME_INDEX_MESSAGE: &str = "Another entry with the same name already exists.";

/// The model classes of this unit, in the order of the Python file: the file
/// only defines `account.move` (the `_inherit` mixins come from other addons).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(model::AccountMove)]
}
