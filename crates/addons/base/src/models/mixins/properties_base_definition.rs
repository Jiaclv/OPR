//! Port of `odoo/addons/base/models/properties_base_definition.py`
//! (unit base-mixins).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};

/// `properties.base.definition` (a `models.Model`): models storing the
/// properties definition of the record without parent.
pub struct PropertiesBaseDefinition;

impl ModelDef for PropertiesBaseDefinition {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("properties.base.definition")
            .description("Properties Base Definition")
            // `models.Constraint` derives its name from the attribute name
            .sql_constraint(SqlConstraint::new(
                "unique_properties_field_id",
                "UNIQUE(properties_field_id)",
                "Only one definition per properties field",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("properties_field_id", "ir.model.fields").required(true).ondelete("cascade"),
            FieldDef::properties_definition("properties_definition").string("Properties Definition"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_display_name", _compute_display_name).depends(&["properties_field_id"]),
            Method::new("_check_properties_field_id", _check_properties_field_id)
                .constrains(&["properties_field_id"]),
            Method::new("write", write),
            Method::new("_get_definition_for_property_field", _get_definition_for_property_field),
            Method::new(
                "_get_definition_id_for_property_field",
                _get_definition_id_for_property_field,
            )
            // @api.ormcache("model_name", "field_name", cache='stable')
            .ormcache("stable", &["model_name", "field_name"]),
        ]
    }
}

/// The display name of a definition: `"{model description} Properties"`
/// (properties_base_definition.py:30).
fn properties_display_name(model_description: &str) -> String {
    format!("{model_description} Properties")
}

/// The message of `_check_properties_field_id` for the invalid field names
/// (properties_base_definition.py:39).
fn properties_check_error_message(field_names: &[&str]) -> String {
    format!(
        "The definition needs to be linked to a properties field. Those fields are not: {}.",
        field_names.join(", ")
    )
}

odoo_orm::method! {
    /// `_compute_display_name(self)` (properties_base_definition.py:24).
    async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for definition in recs.iter() {
            let properties_field_id = definition.recs("properties_field_id").await?;
            let model = properties_field_id.get("model").await?;
            let Some(model) = model.as_str().filter(|model| !model.is_empty()) else {
                definition.set("display_name", false).await?;
                continue;
            };
            // Python: `self.env[definition.properties_field_id.model]._description`
            let description = recs.env().registry().get_model(model)?.description().to_string();
            definition.set("display_name", properties_display_name(&description)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_properties_field_id(self)` (`@api.constrains("properties_field_id")`,
    /// properties_base_definition.py:36).
    async fn _check_properties_field_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let fields = recs.mapped_recs("properties_field_id").await?;
        let invalid_fields = fields
            .filtered(|f| Box::pin(async move { Ok(!f.get("ttype").await?.py_eq(&v!("properties"))) }))
            .await?;
        if !invalid_fields.is_empty() {
            let names: Vec<String> = invalid_fields.mapped("name").await?
                .iter()
                .map(|name| name.as_str().unwrap_or_default().to_string())
                .collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            return Err(OdooError::validation(properties_check_error_message(&names)));
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `write(self, vals)` (properties_base_definition.py:42).
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        if vals.contains_key("properties_field_id") {
            return Err(OdooError::access("You can not change the field of a base definition"));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `_get_definition_for_property_field(self, model_name, field_name)`
    /// (properties_base_definition.py:47).
    async fn _get_definition_for_property_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.opt("model_name")?
            .ok_or_else(|| OdooError::internal("missing required argument 'model_name'"))?;
        let field_name: String = p.opt("field_name")?
            .ok_or_else(|| OdooError::internal("missing required argument 'field_name'"))?;
        p.done()?;
        let ret = recs
            .call(
                "_get_definition_id_for_property_field",
                &[Value::from(model_name), Value::from(field_name)],
                &Object::new(),
            )
            .await?;
        let Ret::Value(definition_id) = ret else {
            return Err(OdooError::internal("_get_definition_id_for_property_field did not return an id"));
        };
        let definition_id = Id::from_value(&definition_id)?;
        Ok(Ret::Records(recs.browse(definition_id)))
    }
}

odoo_orm::method! {
    /// `_get_definition_id_for_property_field(self, model_name, field_name)`
    /// (`@api.ormcache("model_name", "field_name", cache='stable')`,
    /// properties_base_definition.py:51).
    async fn _get_definition_id_for_property_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.opt("model_name")?
            .ok_or_else(|| OdooError::internal("missing required argument 'model_name'"))?;
        let field_name: String = p.opt("field_name")?
            .ok_or_else(|| OdooError::internal("missing required argument 'field_name'"))?;
        p.done()?;
        let domain = Value::from_vec([
            Value::from_vec([v!("properties_field_id.model"), v!("="), Value::from(model_name.clone())]),
            Value::from_vec([v!("properties_field_id.name"), v!("="), Value::from(field_name.clone())]),
        ]);
        let definition_record = recs.sudo(true).search(&domain, 0, Some(1), None).await?;
        let definition_record = if definition_record.is_empty() {
            // Python: `self.env["ir.model.fields"].sudo()._get(model_name, field_name)`
            let ret = recs
                .model("ir.model.fields")
                .sudo(true)
                .call("_get", &[Value::from(model_name), Value::from(field_name)], &Object::new())
                .await?;
            let Ret::Records(field) = ret else {
                return Err(OdooError::internal("ir.model.fields._get did not return a recordset"));
            };
            let field_id = field.id()?;
            recs.sudo(true).create(vec![vals! {"properties_field_id": field_id.to_value()}]).await?
        } else {
            definition_record
        };
        Ok(Ret::Value(definition_record.id()?.to_value()))
    }
}

/// The classes of this Python file, for `mixins::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(PropertiesBaseDefinition)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The display name format (properties_base_definition.py:30).
    #[test]
    fn test_properties_display_name() {
        assert_eq!(properties_display_name("Partner"), "Partner Properties");
        assert_eq!(properties_display_name("Task"), "Task Properties");
    }

    /// The validation error message (properties_base_definition.py:39).
    #[test]
    fn test_properties_check_error_message() {
        assert_eq!(
            properties_check_error_message(&["x_color"]),
            "The definition needs to be linked to a properties field. Those fields are not: x_color."
        );
        assert_eq!(
            properties_check_error_message(&["x_color", "x_size"]),
            "The definition needs to be linked to a properties field. Those fields are not: x_color, x_size."
        );
    }

    /// The model declaration: constraint name (derived from the attribute
    /// name) and fields.
    #[test]
    fn test_meta_and_fields() {
        let meta = PropertiesBaseDefinition.meta();
        assert_eq!(meta.name.as_deref(), Some("properties.base.definition"));
        assert_eq!(meta.description.as_deref(), Some("Properties Base Definition"));
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "unique_properties_field_id");
        assert_eq!(meta.sql_constraints[0].definition, "UNIQUE(properties_field_id)");

        let fields = PropertiesBaseDefinition.fields();
        let field = fields.iter().find(|f| f.name == "properties_field_id").unwrap();
        assert_eq!(field.required, Some(true));
        assert_eq!(field.comodel(), Some("ir.model.fields"));
        let field = fields.iter().find(|f| f.name == "properties_definition").unwrap();
        assert!(matches!(field.ty, odoo_orm::fields::FieldType::PropertiesDefinition));
    }
}
