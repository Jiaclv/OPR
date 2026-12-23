//! Port of `odoo/addons/account/models/res_groups.py` (unit
//! account-mdl-res_currency): the `ResGroups` extension of `res.groups`
//! listing the light groups account adds.

use odoo::prelude::*;

use odoo_orm::method;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
/// `class ResGroups(models.Model)` (res_groups.py:6): `_inherit = 'res.groups'`.
pub struct ResGroups;

impl ModelDef for ResGroups {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.groups"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the file declares no field of its own
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_get_light_group_xmlids", _get_light_group_xmlids)]
    }
}

method! {
    /// `_get_light_group_xmlids(self)` (res_groups.py:9): the xml ids of the
    /// groups that stay "light" (checked without the full access rules), the
    /// two account groups appended to the base list.
    pub async fn _get_light_group_xmlids(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `*super()._get_light_group_xmlids(), 'account.group_cash_rounding',
        //  'account.group_delivery_invoice_address'`
        let mut xmlids = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(value) => value.as_slice().map(|items| items.to_vec()).unwrap_or_default(),
            Ret::None => Vec::new(),
            Ret::Records(_) => {
                return Err(OdooError::internal("res.groups._get_light_group_xmlids did not return a list"))
            }
        };
        xmlids.push(v!("account.group_cash_rounding"));
        xmlids.push(v!("account.group_delivery_invoice_address"));
        Ok(Ret::Value(Value::from_vec(xmlids)))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;


    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::records::Records;
    use odoo_orm::registry::Registry;

    // The base `_get_light_group_xmlids` standing for the base addon's.
    method! {
        async fn base_light_groups(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!(["base.group_user"])))
        }
    }

    #[tokio::test]
    async fn test_light_group_xmlids_extend_the_base_list() {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("res.groups", ModelMeta::new("res.groups"));
        class.fields.insert("id".into(), FieldDef::id());
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        chains.entry("_get_light_group_xmlids".to_string()).or_default().push(Method::new(
            "_get_light_group_xmlids",
            base_light_groups,
        ));
        chains.entry("_get_light_group_xmlids".to_string()).or_default().insert(
            0,
            Method::new("_get_light_group_xmlids", _get_light_group_xmlids),
        );
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
        registry.set_model("res.groups", Arc::new(class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let class = env.registry().models.get("res.groups").unwrap().clone();
        let recs = Records::new(env, class, ());
        let xmlids = recs.call("_get_light_group_xmlids", &[], &Object::new()).await.unwrap();
        let Ret::Value(xmlids) = xmlids else { panic!("expected a value") };
        assert_eq!(
            xmlids,
            v!(["base.group_user", "account.group_cash_rounding", "account.group_delivery_invoice_address"]),
        );
    }

    #[test]
    fn test_meta_is_a_pure_extension() {
        let meta = ResGroups.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["res.groups".to_string()]);
        assert!(ResGroups.fields().is_empty());
    }
}
