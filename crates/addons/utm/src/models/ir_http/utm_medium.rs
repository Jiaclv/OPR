//! Port of `odoo/addons/utm/models/utm_medium.py` (45 lines): the `utm.medium`
//! model — the marketing media of the tracking mixin.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};

use super::utm_mixin;

/// `utm.medium` (utm_medium.py:9).
pub struct UtmMedium;

impl ModelDef for UtmMedium {
    fn module(&self) -> &'static str {
        "utm"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("utm.medium")
            .description("UTM Medium")
            .order("name")
            .sql_constraint(SqlConstraint::new("_unique_name", "UNIQUE(name)", "The name must be unique"))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Medium Name").required(true).translate(false).copy(true),
            FieldDef::boolean("active").default(v!(true)),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("create", create).model().create_multi(),
            Method::new("_unlink_except_utm_medium_record", _unlink_except_utm_medium_record).ondelete(false),
        ]
    }
}

odoo_orm::method! {
    /// `create(self, vals_list)` (utm_medium.py:23, `@api.model_create_multi`):
    /// make every name unique through the utm.mixin helper.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        // a single dict of values is accepted for backward compatibility
        let vals_list: Vec<Value> = match vals_list_value {
            Value::Object(_) => vec![vals_list_value],
            value => Vec::<Value>::from_value(&value)?,
        };
        p.done()?;
        let mut vals_list: Vec<Object> = vals_list
            .iter()
            .map(|vals| {
                vals.as_object().cloned().ok_or_else(|| {
                    OdooError::internal(format!("invalid vals in create: {}", vals.py_repr()))
                })
            })
            .collect::<OdooResult<_>>()?;
        let names: Vec<Value> = vals_list
            .iter()
            .map(|vals| vals.get("name").cloned().unwrap_or(null))
            .collect();
        let Ret::Value(new_names) = recs
            .model("utm.mixin")
            .call("_get_unique_names", &[v!(recs.model_name()), Value::from_vec(names)], &Object::new())
            .await?
        else {
            return Err(OdooError::internal("_get_unique_names did not return a value"));
        };
        let Some(new_names) = new_names.as_array() else {
            return Err(OdooError::internal("_get_unique_names did not return a list"));
        };
        for (vals, new_name) in vals_list.iter_mut().zip(new_names.iter()) {
            vals.insert("name".to_string(), new_name.clone());
        }
        // `super().create(vals_list)`
        cx.call_super(recs, &[Value::from_vec(vals_list)], kwargs).await
    }
}

odoo_orm::method! {
    /// `_unlink_except_utm_medium_record(self)` (utm_medium.py:30,
    /// `@api.ondelete(at_uninstall=False)`): the required media cannot be
    /// deleted.
    pub async fn _unlink_except_utm_medium_record(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `self.env['utm.mixin'].SELF_REQUIRED_UTM_REF` — the property
        // of this unit (see `utm_mixin::self_required_utm_ref`)
        let utm_medium_xml_ids = utm_mixin::SELF_REQUIRED_UTM_REF
            .iter()
            .filter(|(_key, (_label, model))| *model == "utm.medium")
            .map(|(key, _value)| *key);

        for xml_id in utm_medium_xml_ids {
            let utm_medium = recs.env().ref_(xml_id, false).await?;
            if let Some(utm_medium) = utm_medium {
                if utm_medium.is_empty() {
                    continue;
                }
                if recs.contains(&utm_medium)? {
                    let name = utm_medium.get("name").await?.to_string();
                    return Err(OdooError::user(format!(
                        "Oops, you can't delete the Medium '{name}'.\n\
                         Doing so would be like tearing down a load-bearing wall \u{2014} not the best idea."
                    )));
                }
            }
        }
        Ok(Ret::None)
    }
}
