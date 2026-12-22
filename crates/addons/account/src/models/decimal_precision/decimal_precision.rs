//! Port of `odoo/addons/account/models/decimal_precision.py` (unit
//! account-mdl-decimal_precision): the `DecimalPrecision` extension that
//! relaxes the discount and unit-of-measure precisions while the
//! price-computation recursion guard is active on the cursor.

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;

/// `class DecimalPrecision(models.Model)` (decimal_precision.py:4):
/// `_inherit = 'decimal.precision'`.
pub struct DecimalPrecision;

impl ModelDef for DecimalPrecision {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["decimal.precision"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the file declares no field of its own
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("precision_get", precision_get).model(),
        ]
    }
}

odoo_orm::method! {
    /// `precision_get(self, application)` (decimal_precision.py:8), `@api.model`:
    /// while the cursor cache disables the recursion of the price
    /// computations (`account_disable_recursion_stack`), the discount and
    /// unit-of-measure precisions are enlarged so the intermediate roundings do
    /// not lose digits.
    pub async fn precision_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let application: String = p.get("application", String::new())?;
        p.done()?;
        // `stackmap = self.env.cr.cache.get('account_disable_recursion_stack', {})`
        let stackmap = recs
            .env()
            .cr()
            .cache
            .lock()
            .expect("cr.cache lock")
            .get("account_disable_recursion_stack")
            .cloned()
            .unwrap_or_else(|| Value::Object(Object::new()));
        if stackmap.get("ignore_discount_precision").map_or(false, Value::is_truthy) {
            if application == "Discount" {
                return Ok(Ret::Value(v!(13)));
            }
            if application == "Product Unit" {
                return Ok(Ret::Value(v!(10)));
            }
        }
        cx.call_super(recs, args, kwargs).await
    }
}

/// The classes of this Python file, for the unit's `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(DecimalPrecision)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::records::Records;
    use odoo_orm::registry::Registry;

    /// The `Value` of a call that must return one.
    fn ret_value(ret: Ret, what: &str) -> Value {
        match ret {
            Ret::Value(value) => value,
            _ => panic!("{what} did not return a value"),
        }
    }

    // A stand-in for the base addon's `precision_get` (2 digits), so the
    // chain has a super implementation to call.
    odoo_orm::method! {
        async fn fake_base_precision_get(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let _application: String = p.get("application", String::new())?;
            p.done()?;
            Ok(Ret::Value(v!(2)))
        }
    }

    /// The registry with `decimal.precision` carrying the account override on
    /// top of the fake base implementation, and its detached environment (a
    /// null cursor: no database).
    fn fixture() -> (Environment, Records) {
        let mut registry = Registry::init("test_db_dp", Vec::new());
        let mut class = ModelClass::new("decimal.precision", ModelMeta::new("decimal.precision"));
        class.fields.insert("id".into(), FieldDef::id());
        let mut chains: HashMap<String, Vec<Method>> = HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        // the base implementation, then the account override on top
        chains
            .entry("precision_get".to_string())
            .or_default()
            .push(Method::new("precision_get", fake_base_precision_get));
        chains
            .entry("precision_get".to_string())
            .or_default()
            .insert(0, Method::new("precision_get", precision_get).model());
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
        registry.set_model("decimal.precision", Arc::new(class));
        let env = Environment::null_cursor(Arc::new(registry));
        let recs = env.model("decimal.precision");
        (env, recs)
    }

    #[test]
    fn test_meta_is_a_pure_extension_of_decimal_precision() {
        let def = DecimalPrecision;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["decimal.precision".to_string()]);
        assert!(def.fields().is_empty());
        let methods = def.methods();
        assert_eq!(methods.len(), 1);
        assert_eq!(methods[0].name, "precision_get");
        assert!(methods[0].flags.model); // @api.model
    }

    #[tokio::test]
    async fn test_precision_get_relaxes_under_the_recursion_guard() {
        let (env, recs) = fixture();
        // without the guard: the base precision applies (the fake base says 2)
        assert_eq!(
            ret_value(recs.call("precision_get", &[v!("Discount")], &Object::new()).await.unwrap(), "precision_get"),
            v!(2),
        );

        // `self.env.cr.cache['account_disable_recursion_stack'] = {'ignore_discount_precision': True}`
        env.cr().cache.lock().expect("cr.cache lock").insert(
            "account_disable_recursion_stack".to_string(),
            v!({"ignore_discount_precision": true}),
        );
        async fn precision_of(recs: &Records, application: &str) -> Value {
            let ret = recs.call("precision_get", &[v!(application)], &Object::new()).await.unwrap();
            ret_value(ret, "precision_get")
        }
        assert_eq!(precision_of(&recs, "Discount").await, v!(13));
        assert_eq!(precision_of(&recs, "Product Unit").await, v!(10));
        // the other applications keep the base precision
        assert_eq!(precision_of(&recs, "Product").await, v!(2));
    }
}
