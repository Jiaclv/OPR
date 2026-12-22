//! Port of `odoo/addons/base/models/ir_module.py` lines 80-108 --
//! `IrModuleCategory` (unit base-ir-module).

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::prelude::*;

use super::RetExt;

/// `IrModuleCategory(models.Model)`: `_name = 'ir.module.category'`.
pub struct IrModuleCategory;

impl ModelDef for IrModuleCategory {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.module.category")
            .description("Application")
            .order("sequence, name, id")
            .allow_sudo_commands(false)
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name").required(true).translate(true),
            FieldDef::many2one("parent_id", "ir.module.category")
                .string("Parent Application")
                .index(true),
            FieldDef::one2many("child_ids", "ir.module.category", "parent_id")
                .string("Child Applications"),
            FieldDef::one2many("module_ids", "ir.module.module", "category_id").string("Modules"),
            FieldDef::one2many("privilege_ids", "res.groups.privilege", "category_id")
                .string("Privileges"),
            FieldDef::text("description").string("Description").translate(true),
            FieldDef::integer("sequence").string("Sequence"),
            FieldDef::boolean("visible").string("Visible").default(v!(true)),
            FieldDef::boolean("exclusive").string("Exclusive"),
            FieldDef::char("xml_id").string("External ID").compute("_compute_xml_id"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_xml_id", _compute_xml_id),
            Method::new("_check_parent_not_circular", _check_parent_not_circular)
                .constrains(&["parent_id"]),
        ]
    }
}

odoo_orm::method! {
    /// `_compute_xml_id(self)` (ir_module.py:97): the external id of each
    /// category, taken from `ir.model.data` (the first one when there are
    /// several).
    async fn _compute_xml_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // xml_ids = defaultdict(list)
        let mut xml_ids: std::collections::HashMap<i64, Vec<String>> = std::collections::HashMap::new();
        let domain = v!([v!(["model", "=", recs.model_name()]), v!(["res_id", "in", Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>())])]);
        let data = recs
            .model("ir.model.data")
            .sudo(true)
            .search_read(
                Some(&domain),
                Some(vec!["module".to_string(), "name".to_string(), "res_id".to_string()]),
                0,
                None,
                None,
                Object::new(),
            )
            .await?;
        for row in data.as_array().unwrap_or(&Vec::new()) {
            let Some(res_id) = row.get("res_id").and_then(Value::as_i64) else { continue };
            let module = row.get("module").and_then(Value::as_str).unwrap_or_default();
            let name = row.get("name").and_then(Value::as_str).unwrap_or_default();
            xml_ids.entry(res_id).or_default().push(format!("{module}.{name}"));
        }
        for cat in recs.iter() {
            let id = cat.id()?.as_i64().unwrap_or(0);
            let xml_id = xml_ids.get(&id).and_then(|ids| ids.first()).cloned().unwrap_or_default();
            cat.set("xml_id", Value::from(xml_id)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_parent_not_circular(self)` (ir_module.py:106,
    /// `@api.constrains('parent_id')`).
    async fn _check_parent_not_circular(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `if self._has_cycle():` -- the `BaseModel._has_cycle` helper
        // (orm/models.py:5127) is not ported by the ORM yet.
        if recs.call("_has_cycle", &[], &Object::new()).await?.into_value()?.is_truthy() {
            return Err(OdooError::validation("Error ! You cannot create recursive categories."));
        }
        Ok(Ret::None)
    }
}

/// The classes of the `ir_module.py` part this submodule carries, for the
/// `defs()` of the unit.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrModuleCategory)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The selection of the `xml_id` compute is registered (the meta/fields
    /// shape, checked without a database).
    #[test]
    fn test_meta_and_fields() {
        let category = IrModuleCategory;
        assert_eq!(category.module(), "base");
        let meta = category.meta();
        assert_eq!(meta.name.as_deref(), Some("ir.module.category"));
        assert_eq!(meta.description.as_deref(), Some("Application"));
        assert_eq!(meta.order.as_deref(), Some("sequence, name, id"));
        assert_eq!(meta.allow_sudo_commands, Some(false));
        let fields = category.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name",
                "parent_id",
                "child_ids",
                "module_ids",
                "privilege_ids",
                "description",
                "sequence",
                "visible",
                "exclusive",
                "xml_id",
            ]
        );
        // the parent points at the model itself
        let parent = fields.iter().find(|f| f.name == "parent_id").expect("parent_id");
        assert_eq!(parent.comodel(), Some("ir.module.category"));
    }

    /// defs() registers the category (smoke test of the export used by the
    /// entry `defs()`).
    #[test]
    fn test_defs() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].meta().name.as_deref(), Some("ir.module.category"));
    }
}
