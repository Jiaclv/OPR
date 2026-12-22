//! Port of `odoo/addons/account/models`: `account_document_import_mixin.py
//! (567)`, `account_full_reconcile.py (62)`, `account_incoterms.py (25)`
//! (unit account-mdl-account_document_import_mixin).
//!
//! One Rust submodule per Python file, all re-declared here so callers keep
//! `account_document_import_mixin::account_document_import_mixin` etc.; the
//! entry keeps only the submodule declarations and the aggregated `defs()`
//! (same split as `base::models::ir_misc`).
//!
//! Explicit `#[path]` so the submodules resolve the same way both in the real
//! crate (models.rs → src/models/account_document_import_mixin.rs) and in the
//! unit scratch crates, which load this file through
//! `#[path = ".../src/models/account_document_import_mixin.rs"]`.

#[path = "account_document_import_mixin/account_document_import_mixin.rs"]
pub mod account_document_import_mixin;
#[path = "account_document_import_mixin/account_full_reconcile.rs"]
pub mod account_full_reconcile;
#[path = "account_document_import_mixin/account_incoterms.rs"]
pub mod account_incoterms;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;

/// The model classes of this unit, in the order of the Python files.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(account_document_import_mixin::AccountDocumentImportMixin),
        Arc::new(account_full_reconcile::AccountFullReconcile),
        Arc::new(account_incoterms::AccountIncoterms),
    ]
}
