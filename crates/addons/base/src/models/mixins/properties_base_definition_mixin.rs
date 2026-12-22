//! Port of `odoo/addons/base/models/properties_base_definition_mixin.py`
//! (unit base-mixins).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::model_class::ModelMeta;

/// `properties.base.definition.mixin` (a `models.AbstractModel`): mixin that
/// add properties without parent on a model.
pub struct PropertiesBaseDefinitionMixin;

impl ModelDef for PropertiesBaseDefinitionMixin {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("properties.base.definition.mixin")
            .abstract_()
            .description("Properties Base Definition Mixin")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::properties("properties")
                .string("Properties")
                .definition("properties_base_definition_id.properties_definition")
                .copy(true),
            // `compute_sql="_compute_sql_properties_base_definition_id"` has no
            // `FieldDef` slot in the port yet (see the status file)
            FieldDef::many2one("properties_base_definition_id", "properties.base.definition")
                .compute("_compute_properties_base_definition_id")
                .compute_sudo(true)
                .exportable(false)
                .search("_search_properties_base_definition_id"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_properties_base_definition_id", _compute_properties_base_definition_id).private(),
            Method::new("_compute_sql_properties_base_definition_id", _compute_sql_properties_base_definition_id).private(),
            Method::new("_search_properties_base_definition_id", _search_properties_base_definition_id).private(),
            Method::new("create", create).create_multi(),
        ]
    }
}

/// Whether the `_search_properties_base_definition_id` value list contains the
/// definition id (`properties_base_definition_id in value` in Python): the
/// port returns `Domain.TRUE`/`FALSE` as their canonical list form.
fn value_list_contains_id(definition_id: &Value, value: &[Value]) -> bool {
    value.iter().any(|item| item.py_eq(definition_id))
}

odoo_orm::method! {
    /// `_compute_properties_base_definition_id(self)`
    /// (properties_base_definition_mixin.py:27).
    async fn _compute_properties_base_definition_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let ret = recs
            .model("properties.base.definition")
            .call(
                "_get_definition_for_property_field",
                &[v!(recs.model_name()), v!("properties")],
                &Object::new(),
            )
            .await?;
        let Ret::Records(definition) = ret else {
            return Err(OdooError::internal(
                "_get_definition_for_property_field did not return a recordset",
            ));
        };
        let definition_id = definition.id()?.to_value();
        for record in recs.iter() {
            // Needed to add the default properties values
            record.set("properties_base_definition_id", definition_id.clone()).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_sql_properties_base_definition_id(self, table)`: allow the
    /// export to work (properties_base_definition_mixin.py:31). The
    /// `FieldDef::compute_sql` slot exists in the ORM (`ComputeSqlSpec`) but
    /// nothing consumes it yet and a `SQL` object cannot cross `Ret` (no
    /// token on `odoo_tools::sql::SQL`), so this keeps its signature only.
    async fn _compute_sql_properties_base_definition_id(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!(
            "TODO(port): properties_base_definition_mixin.py:31 -- the ORM has the ComputeSqlSpec \
             slot but no consumer and SQL has no token to cross Ret (odoo-orm gap)"
        )
    }
}

odoo_orm::method! {
    /// `_search_properties_base_definition_id(self, operator, value)`
    /// (properties_base_definition_mixin.py:37). Python returns
    /// `NotImplemented` for other operators; the port raises the equivalent
    /// internal error.
    async fn _search_properties_base_definition_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.opt("operator")?
            .ok_or_else(|| OdooError::internal("missing required argument 'operator'"))?;
        let value: Value = p.opt("value")?.unwrap_or(null);
        p.done()?;
        if operator != "in" {
            return Err(OdooError::internal(
                "_search_properties_base_definition_id only supports the 'in' operator",
            ));
        }
        let ret = recs
            .model("properties.base.definition")
            .sudo(true)
            .call(
                "_get_definition_id_for_property_field",
                &[v!(recs.model_name()), v!("properties")],
                &Object::new(),
            )
            .await?;
        let Ret::Value(properties_base_definition_id) = ret else {
            return Err(OdooError::internal(
                "_get_definition_id_for_property_field did not return an id",
            ));
        };
        // Python: `if not isinstance(value, Iterable): value = (value,)`
        let value_list = match &value {
            Value::Array(items) => items.clone(),
            other => vec![other.clone()],
        };
        Ok(Ret::Value(if value_list_contains_id(&properties_base_definition_id, &value_list) {
            // Domain.TRUE
            v!([v!([1, "=", 1])])
        } else {
            // Domain.FALSE
            v!([v!([0, "=", 1])])
        }))
    }
}

odoo_orm::method! {
    /// `create(self, vals_list)` (`@api.model_create_multi`,
    /// properties_base_definition_mixin.py:49).
    async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let ret = recs
            .model("properties.base.definition")
            .call(
                "_get_definition_id_for_property_field",
                &[v!(recs.model_name()), v!("properties")],
                &Object::new(),
            )
            .await?;
        let Ret::Value(parent) = ret else {
            return Err(OdooError::internal(
                "_get_definition_id_for_property_field did not return an id",
            ));
        };
        let mut new_vals_list = vals_list.clone();
        for vals in &mut new_vals_list {
            // Needed to add the default properties values
            if let Some(vals) = vals.as_object_mut() {
                vals.insert("properties_base_definition_id".to_string(), parent.clone());
            }
        }
        cx.call_super(recs, &[Value::from_vec(new_vals_list)], kwargs).await
    }
}

/// The classes of this Python file, for `mixins::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(PropertiesBaseDefinitionMixin)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The TRUE/FALSE decision of `_search_properties_base_definition_id`
    /// (properties_base_definition_mixin.py:46): `id in value`.
    #[test]
    fn test_value_list_contains_id() {
        let definition_id = v!(7);
        assert!(value_list_contains_id(&definition_id, &[v!(3), v!(7), v!(9)]));
        assert!(value_list_contains_id(&definition_id, &[v!(7)]));
        assert!(!value_list_contains_id(&definition_id, &[v!(3), v!(9)]));
        assert!(!value_list_contains_id(&definition_id, &[]));
        // a single (non-list) value is wrapped, like Python's `(value,)`
        assert!(value_list_contains_id(&definition_id, &[definition_id.clone()]));
    }

    /// The field declarations of the mixin: the properties definition path,
    /// copy flag, and the many2one's compute/search parameters.
    #[test]
    fn test_fields() {
        let fields = PropertiesBaseDefinitionMixin.fields();
        let properties = fields.iter().find(|f| f.name == "properties").unwrap();
        assert!(matches!(properties.ty, odoo_orm::fields::FieldType::Properties));
        assert_eq!(properties.copy, Some(true));
        match &properties.args {
            odoo_orm::fields::FieldArgs::Properties { definition } => {
                assert_eq!(definition.as_deref(), Some("properties_base_definition_id.properties_definition"));
            }
            _ => panic!("properties field without its definition"),
        }

        let m2o = fields.iter().find(|f| f.name == "properties_base_definition_id").unwrap();
        assert_eq!(m2o.comodel(), Some("properties.base.definition"));
        assert_eq!(m2o.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_properties_base_definition_id"));
        assert_eq!(m2o.compute_sudo, Some(true));
        assert_eq!(m2o.exportable, Some(false));
        assert_eq!(m2o.search.as_ref().and_then(|s| s.as_name()), Some("_search_properties_base_definition_id"));
    }
}
