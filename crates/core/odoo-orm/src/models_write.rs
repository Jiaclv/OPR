//! Port of `odoo/orm/models.py lines 3660-4087, 5830-5833` (unit: orm-crud).

//! STATUS: not started.

use crate::method::Method;

/// The methods of `BaseModel` ported by this unit; the registry prepends them
/// to the method chain of every model (`crate::models::base_model_methods`).
pub fn base_methods() -> Vec<Method> {
    Vec::new()
}
