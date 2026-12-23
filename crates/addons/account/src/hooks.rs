//! Port of the hooks of `odoo/addons/account/__init__.py: def _set_fiscal_country@4 (helper); def _create_batch_payment_sequence@13 (helper); def _account_post_init@22 (post_init_hook)` (unit account-hooks).
//!
//! STATUS: not started.

use odoo_orm::addon::AddonHooks;

/// The lifecycle hooks the manifest of the addon names (`pre_init_hook`,
/// `post_init_hook`, `uninstall_hook`); `None` where it names none.
pub fn hooks() -> AddonHooks {
    AddonHooks::default()
}
