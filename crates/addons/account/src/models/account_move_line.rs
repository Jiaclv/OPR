//! Port of `odoo/addons/account/models/account_move_line.py` lines 1-1462
//! (unit account-mdl-account_move_line): the module-level content plus the
//! *defining* part of `AccountMoveLine` (`account.move.line`, the journal
//! items) — its meta attributes, every field, the SQL constraints and the
//! methods whose `def` lies in the range.
//!
//! The methods whose `def` is after line 1462 belong to the sibling units
//! account-mdl-account_move_line_2 / account-mdl-account_move_line_3, which
//! register them on the same model through `ModelMeta::extending(&[
//! "account.move.line"])`.
//!
//! Submodules, by theme (the Python order is kept inside each of them):
//! - [`model`]: the `ModelDef` description (meta, fields, method registration);
//! - [`helpers`]: small shared helpers used by the compute methods;
//! - [`views`]: the view/`read_group` overrides — Python L577-616;
//! - [`computes`]: the journal-entry computes — Python L622-826 (display type,
//!   partner, currency, name, label, account, storno, balance, debit/credit,
//!   currency rate, amount in currency, quantity, sequence);
//! - [`computes_residual`]: the consolidation / residual computes — Python
//!   L954-1219;
//! - [`computes_invoice`]: the invoice computes — Python L1222-1462 (totals,
//!   unit price, taxes, discount allocation, early-payment discount);
//! - [`sql_computes`]: the `compute_sql=` methods of the Python file.

// The submodules carry explicit `#[path]` attributes: the unit crate includes
// this file through a `#[path]` on `mod account_move_line`, which makes
// implicit submodule resolution look next to the including file instead of
// next to this one. With the explicit paths both the unit crate and the real
// crate (`src/models.rs` doing a plain `pub mod account_move_line;`) resolve
// the same files.
#[path = "account_move_line/model.rs"]
pub mod model;
#[path = "account_move_line/helpers.rs"]
pub mod helpers;
#[path = "account_move_line/views.rs"]
pub mod views;
#[path = "account_move_line/computes.rs"]
pub mod computes;
#[path = "account_move_line/computes_residual.rs"]
pub mod computes_residual;
#[path = "account_move_line/computes_invoice.rs"]
pub mod computes_invoice;
#[path = "account_move_line/sql_computes.rs"]
pub mod sql_computes;

#[cfg(test)]
#[path = "account_move_line/tests.rs"]
mod tests;

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;

/// `_logger = logging.getLogger(__name__)` (account_move_line.py:18). The
/// Python logger has the module path as its name; the port's units of this
/// file log through the `log` crate with this target.
pub const LOGGER_NAME: &str = "odoo.addons.account.models.account_move_line";

/// `_ignore_tax_lock_date = object()` (account_move_line.py:19): a private
/// sentinel a caller puts in the context
/// (`with_context(ignore_tax_lock_date=_ignore_tax_lock_date)`) to bypass the
/// tax lock-date checks of `_check_tax_lock_date` (account_move_line.py:1912,
/// ported by a sibling unit, which compares the context value against it by
/// identity). Python compares it by identity; the port uses this marker value
/// compared with Python equality.
#[allow(non_snake_case)]
pub fn IGNORE_TAX_LOCK_DATE() -> Value {
    v!("IGNORE_TAX_LOCK_DATE")
}

/// The class-level database indexes of `AccountMoveLine` (`models.Index` class
/// attributes, account_move_line.py:569-575). The composed model class of the
/// port only collects the SQL *constraints* (`ModelMeta::sql_constraints`,
/// `model_classes.rs::collect_table_objects`); indexes declared as class
/// attributes have no registration path yet. They are kept here as data, in
/// the order of the Python file, for the integrator to wire into the schema
/// machinery (the SQL index name is `{table}_{attribute name}`).
///
/// INTEGRATION: register these with the schema setup once `ModelMeta` (or
/// `collect_table_objects`) carries index table objects.
pub const CLASS_INDEXES: &[(&str, &str, bool)] = &[
    // (attribute name, definition, unique)
    // change index on partner_id to a multi-column index on (partner_id, ref),
    // the new index will behave in the same way when we search on partner_id,
    // with the addition of being optimal when having a query that will search
    // on partner_id and ref at the same time (which is the case when we open
    // the bank reconciliation widget)
    ("_partner_id_ref_idx", "(partner_id, ref)", false),
    ("_date_name_id_idx", "(date desc, move_name desc, id)", false),
    // Match exactly how the ORM converts domains to ensure the query planner
    // uses it
    (
        "_unreconciled_index",
        "(account_id, partner_id) WHERE reconciled IS NOT TRUE",
        false,
    ),
    ("_journal_id_neg_amnt_residual_idx", "(journal_id) WHERE amount_residual < 0", false),
    // covers the standard index on account_id
    ("_account_id_date_idx", "(account_id, date)", false),
];

/// The model classes of this unit, in the order of the Python file: the file
/// only defines `account.move.line` (the `_inherit` mixins `analytic.mixin`,
/// `mail.track.mixin`, `res.currency.rate.consolidation.mixin` and
/// `product.catalog.line.mixin` come from other addons).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(model::AccountMoveLine)]
}
