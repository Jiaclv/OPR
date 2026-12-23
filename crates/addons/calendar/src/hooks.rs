//! Port of the hooks of `odoo/addons/calendar/__init__.py: def initialize_primary_calendars@9 (post_init_hook)` (unit calendar-hooks).
//!
//! STATUS: not started.

use odoo_orm::addon::AddonHooks;

/// The lifecycle hooks the manifest of the addon names (`pre_init_hook`,
/// `post_init_hook`, `uninstall_hook`); `None` where it names none.
pub fn hooks() -> AddonHooks {
    AddonHooks::default()
}
