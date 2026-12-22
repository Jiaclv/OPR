//! Port of `odoo/addons/mail/models/ir_access.py` (unit mail-mdl-fetchmail):
//! the `ir.access` abstract model, redefined to inherit `mail.thread` and to
//! track its fields.

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

/// `class IrAccess(models.AbstractModel)` (ir_access.py:6):
/// `_name = 'ir.access'`, `_inherit = ['ir.access', 'mail.thread']`.
pub struct IrAccess;

impl ModelDef for IrAccess {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["ir.access".to_string(), "mail.thread".to_string()],
            ..ModelMeta::new("ir.access").abstract_()
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            super::tracked(FieldDef::boolean("active")),
            super::tracked(FieldDef::char("domain")),
            super::tracked(FieldDef::selection("operation", SelectionSpec::Static(Vec::new()))),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_fields() {
        let meta = IrAccess.meta();
        assert_eq!(meta.name.as_deref(), Some("ir.access"));
        assert_eq!(
            meta.inherit,
            vec!["ir.access".to_string(), "mail.thread".to_string()]
        );
        assert!(meta.abstract_);
        let fields = IrAccess.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["active", "domain", "operation"]);
        // every redeclared field is tracked
        for field in &fields {
            assert!(field.has_tracking(), "field {} is tracking=True", field.name);
        }
    }
}
