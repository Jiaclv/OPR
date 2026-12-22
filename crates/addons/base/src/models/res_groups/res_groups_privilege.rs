//! Port of `odoo/addons/base/models/res_groups_privilege.py` (unit
//! base-access): the `res.groups.privilege` model -- a scope regrouping the
//! `res.groups` records shown together in the user form.
//!
//! Kept in the `res_groups/` subdirectory of the unit (the aggregator calls
//! `res_groups::defs()`, which merges this model in).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::prelude::*;

/// `res.groups.privilege` (res_groups_privilege.py:4).
pub struct ResGroupsPrivilege;

impl ModelDef for ResGroupsPrivilege {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.groups.privilege")
            .description("Privilege")
            .order("sequence, name, id")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name").required(true).translate(true),
            FieldDef::text("description").string("Description").translate(true),
            // default=lambda self: self.env._('No') (res_groups_privilege.py:11)
            // -- the lambda ignores the record and translates a constant; the
            // port carries the constant (English, see the status file).
            FieldDef::char("placeholder")
                .string("No group label")
                .default(v!("No"))
                .translate(true)
                .help("Label displayed when the user does not belong of any group of that scope."),
            FieldDef::integer("sequence").string("Sequence").default(v!(100)),
            FieldDef::many2one("category_id", "ir.module.category").string("Category").index(true),
            FieldDef::one2many("group_ids", "res.groups", "privilege_id").string("Groups"),
        ]
    }
}

/// The model classes of this Python file, for `res_groups::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ResGroupsPrivilege)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::MethodSpec;

    #[test]
    fn test_meta_and_fields() {
        let privilege = ResGroupsPrivilege;
        let meta = privilege.meta();
        assert_eq!(meta.name.as_deref(), Some("res.groups.privilege"));
        assert_eq!(meta.description.as_deref(), Some("Privilege"));
        assert_eq!(meta.order.as_deref(), Some("sequence, name, id"));
        let names: Vec<String> = privilege.fields().iter().map(|f| f.name.clone()).collect();
        assert_eq!(names, vec!["name", "description", "placeholder", "sequence", "category_id", "group_ids"]);
        // the defaults (res_groups_privilege.py:11, :13)
        let fields = privilege.fields();
        let placeholder = fields.iter().find(|f| f.name == "placeholder").unwrap();
        assert!(matches!(&placeholder.default, Some(MethodSpec::Static(value)) if value.as_str() == Some("No")));
        let sequence = fields.iter().find(|f| f.name == "sequence").unwrap();
        assert!(matches!(&sequence.default, Some(MethodSpec::Static(value)) if value.as_i64() == Some(100)));
    }

    #[test]
    fn test_defs_lists_the_privilege() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].meta().name.as_deref(), Some("res.groups.privilege"));
    }
}
