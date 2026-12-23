//! Port of the hooks of `odoo/addons/sale/__init__.py: def _post_init_hook@9 (post_init_hook); def _synchronize_crons@15 (helper); def _setup_downpayment_account@21 (helper); def _setup_accrual_accounts@27 (helper)` (unit sale-hooks).
//!
//! STATUS: not started.

use odoo_orm::addon::AddonHooks;

/// The lifecycle hooks the manifest of the addon names (`pre_init_hook`,
/// `post_init_hook`, `uninstall_hook`); `None` where it names none.
pub fn hooks() -> AddonHooks {
    AddonHooks::default()
}
