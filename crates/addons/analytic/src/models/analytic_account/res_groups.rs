//! Port of `odoo/addons/analytic/models/res_groups.py`: the `res.groups`
//! extension listing the "light" groups (res_groups.py:6-13).

use odoo_orm::addon::ModelDef;
use odoo_orm::method;
use odoo_orm::prelude::*;

/// `res.groups` (`_inherit = 'res.groups'`).
pub struct ResGroups;

impl ModelDef for ResGroups {
    fn module(&self) -> &'static str {
        "analytic"
    }

    fn meta(&self) -> odoo_orm::model_class::ModelMeta {
        // `_inherit = 'res.groups'`, no `_name`: a pure extension.
        odoo_orm::model_class::ModelMeta::extending(&["res.groups"])
    }

    fn fields(&self) -> Vec<odoo_orm::fields::FieldDef> {
        // the fields belong to the defining unit (base-access)
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_get_light_group_xmlids", _get_light_group_xmlids)]
    }
}

method! {
    /// `_get_light_group_xmlids(self)` (res_groups.py:9): the xmlids of the
    /// groups whose membership is not worth an audit-log entry, with the
    /// analytic accounting group of this module appended.
    async fn _get_light_group_xmlids(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let ret = cx.call_super(recs, args, kwargs).await?;
        let mut xmlids = match ret {
            Ret::Value(value) => value.as_slice().unwrap_or_default().to_vec(),
            _ => Vec::new(),
        };
        xmlids.push(v!("analytic.group_analytic_accounting"));
        Ok(Ret::Value(Value::from_vec(xmlids)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::shared::fixture;

    #[test]
    fn test_extension_surface() {
        let meta = ResGroups.meta();
        assert_eq!(meta.name, None, "_inherit only");
        assert_eq!(meta.inherit, vec!["res.groups".to_string()]);
        assert!(ResGroups.fields().is_empty());
        let names: Vec<&str> = ResGroups.methods().iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_get_light_group_xmlids"]);
    }

    #[tokio::test]
    async fn test_light_group_xmlids_appends_the_analytic_group() {
        // res_groups.py:9: `*super()._get_light_group_xmlids(), 'analytic...'`.
        let groups = fixture::recs("res.groups");
        let ret = groups.call("_get_light_group_xmlids", &[], &Object::new()).await.unwrap();
        let value = match ret {
            Ret::Value(value) => value,
            _ => panic!("expected a value"),
        };
        assert_eq!(value.as_slice().unwrap(), &[v!("analytic.group_analytic_accounting")]);
    }
}
