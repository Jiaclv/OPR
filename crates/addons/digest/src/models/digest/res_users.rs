//! Port of `odoo/addons/digest/models/res_users.py` (unit digest-mdl-digest):
//! `class ResUsers` (`_inherit = "res.users"`).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::FieldDef;
// the `method!` macro (exported at the crate root, imported through the
// `method` module's namespace)
use odoo_orm::method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::digest_digest::{rec_ids_value, ret_records, ret_value};

/// `class ResUsers(models.Model)` (res_users.py:4).
pub struct ResUsers;

impl ModelDef for ResUsers {
    fn module(&self) -> &'static str {
        "digest"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = "res.users"`, no `_name`: a pure extension.
        ModelMeta::extending(&["res.users"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::many2many("digest_ids", "digest.digest", "", "", "").string("Digests")]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
        ]
    }
}

method! {
    /// `@api.model_create_multi` (res_users.py:9): Automatically subscribe
    /// employee users to default digest if activated
    pub(crate) async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let users = ret_records(cx.call_super(recs, args, kwargs).await?, recs, "create")?;
        let config_parameter = recs.model("ir.config_parameter").sudo(true);
        let default_digest_emails = ret_value(
            config_parameter
                .call("get_bool", &[v!("digest.default_digest_emails")], &Object::new())
                .await?,
            "ir.config_parameter.get_bool",
        )?
        .is_truthy();
        let default_digest_id = ret_value(
            config_parameter
                .call("get_int", &[v!("digest.default_digest_id")], &Object::new())
                .await?,
            "ir.config_parameter.get_int",
        )?
        .as_i64()
        .unwrap_or(0);
        // users.filtered_domain([('share', '=', False)])
        let share_domain = v!([v!(["share", "=", false])]);
        let users_to_subscribe = users.filtered_domain(&Domain::new(&share_domain)?).await?;
        if default_digest_emails && default_digest_id != 0 && !users_to_subscribe.is_empty() {
            let digest = recs
                .model("digest.digest")
                .sudo(true)
                .browse(default_digest_id)
                .exists()
                .await?;
            // users_to_subscribe.digest_ids |= digest
            let current = users_to_subscribe.recs("digest_ids").await?;
            users_to_subscribe
                .set("digest_ids", rec_ids_value(&current.union_one(&digest)?)?)
                .await?;
        }
        Ok(users.into())
    }
}

/// The classes of this unit file, for `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ResUsers)]
}
