//! Port of the hooks of `odoo/addons/base/__init__.py: def post_init@9 (post_init_hook)` (unit base-hooks).
//!
//! STATUS: not started.

use odoo_orm::addon::AddonHooks;

/// The lifecycle hooks the manifest of the addon names (`pre_init_hook`,
/// `post_init_hook`, `uninstall_hook`); `None` where it names none.
pub fn hooks() -> AddonHooks {
    AddonHooks::default()
}
