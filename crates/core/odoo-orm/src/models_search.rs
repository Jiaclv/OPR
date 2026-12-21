//! Port of `odoo/orm/models.py lines 1416-1497, 1521-1622, 2380-2393, 4734-4953, 5048-5125, 5243-5282` (unit: orm-search).

//! STATUS: not started.

use crate::method::Method;

/// The methods of `BaseModel` ported by this unit; the registry prepends them
/// to the method chain of every model (`crate::models::base_model_methods`).
pub fn base_methods() -> Vec<Method> {
    Vec::new()
}
