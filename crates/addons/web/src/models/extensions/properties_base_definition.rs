//! Port of `odoo/addons/web/models/properties_base_definition.py` (unit
//! web-extensions).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

/// `properties.base.definition` extension (`models.Model`,
/// `_inherit = "properties.base.definition"`).
pub struct PropertiesBaseDefinition;

impl ModelDef for PropertiesBaseDefinition {
    fn module(&self) -> &'static str {
        "web"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["properties.base.definition"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("get_properties_base_definition", get_properties_base_definition).model()]
    }
}

odoo_orm::method! {
    /// `get_properties_base_definition(self, model_name, field_name)`
    /// (properties_base_definition.py:9): return the base properties
    /// definition if we can read the model.
    async fn get_properties_base_definition(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let field_name: String = p.get("field_name", String::new())?;
        p.done()?;
        // model = self.env[model_name]
        let model = recs.env().try_model(&model_name)?;
        model.check_access("read").await?;
        // if model._fields[field_name].type != "properties": raise AccessError
        let field = model.class().get_field(&field_name)?;
        if field.ty.python_name() != "properties" {
            return Err(OdooError::access("You can not read that field definition."));
        }
        // return self.sudo().web_search_read(
        //     [["properties_field_id.name", "=", field_name],
        //      ["properties_field_id.model", "=", model_name]],
        //     specification={"display_name": {}, "properties_definition": {}},
        // )
        // (`web_search_read` is the `Base` extension of this addon, unit
        // web-base-1: called dynamically, like RPC does)
        let domain = v!([
            v!(["properties_field_id.name", "=", field_name]),
            v!(["properties_field_id.model", "=", model_name]),
        ]);
        let specification = v!({"display_name": v!({}), "properties_definition": v!({})});
        recs.sudo(true)
            .call(
                "web_search_read",
                &[domain],
                &vals! {"specification": specification},
            )
            .await
    }
}

/// The classes of this file, for `extensions::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(PropertiesBaseDefinition)]
}
