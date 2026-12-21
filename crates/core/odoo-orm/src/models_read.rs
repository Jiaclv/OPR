//! Port of `odoo/orm/models.py lines 2798-2819, 3016-3339` (unit: orm-read).

//! STATUS: not started.

use crate::method::Method;

/// The methods of `BaseModel` ported by this unit; the registry prepends them
/// to the method chain of every model (`crate::models::base_model_methods`).
pub fn base_methods() -> Vec<Method> {
    Vec::new()
}
