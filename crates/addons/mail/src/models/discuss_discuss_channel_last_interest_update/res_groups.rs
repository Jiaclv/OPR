//! Port of `odoo/addons/mail/models/discuss/res_groups.py` (unit
//! mail-mdl-discuss_discuss_channel_last_interest_update): the discuss
//! extension of `res.groups`, subscribing users to their group channels again
//! when the membership changes.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::leaf;

/// `class ResGroups(models.Model)` (res_groups.py:6): `_inherit = "res.groups"`
/// — a pure extension.
pub struct ResGroups;

impl ModelDef for ResGroups {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.groups"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // def write(self, vals) (res_groups.py:9)
            Method::new("write", write),
        ]
    }
}

method! {
    /// `write(self, vals)` (res_groups.py:9).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        // Python: `res = super().write(vals)`
        let res = cx.call_super(recs, &[Value::Object(vals.clone())], kwargs).await?;
        // Python: `if vals.get("user_ids"):`
        if vals.get("user_ids").is_some_and(Value::is_truthy) {
            // Python: `self.env["discuss.channel"].search(
            //     [("group_ids", "in", self.all_implied_ids._ids)])._subscribe_users_automatically()`
            // — `._ids` is the tuple of the implied group ids
            let implied_ids = recs.recs("all_implied_ids").await?;
            let ids: Vec<Value> = implied_ids
                .ids()
                .iter()
                .filter_map(|id| id.as_i64())
                .map(Value::Int)
                .collect();
            let domain = Value::from_vec([leaf("group_ids", "in", Value::from_vec(ids))]);
            let channels = recs.model("discuss.channel").search(&domain, 0, None, None).await?;
            channels.call("_subscribe_users_automatically", &[], &Object::new()).await?;
        }
        Ok(res)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_is_a_pure_extension() {
        let def = ResGroups;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["res.groups".to_string()]);
        let methods = ResGroups.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["write"]);
    }
}
