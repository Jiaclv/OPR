//! Port of `odoo/addons/digest/models/digest_tip.py` (unit digest-mdl-digest):
//! `class DigestTip` (`_name = 'digest.tip'`).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
// the `method!` macro (exported at the crate root, imported through the
// `method` module's namespace)
use odoo_orm::method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class DigestTip(models.Model)` (digest_tip.py:7).
pub struct DigestTip;

impl ModelDef for DigestTip {
    fn module(&self) -> &'static str {
        "digest"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("digest.tip") // _name
            .description("Digest Tip") // _description
            .order("sequence") // _order
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::integer("sequence")
                .string("Sequence")
                .default(v!(1))
                .help("Used to display digest tip in email template base on order"),
            // translate=html_translate — the port has no translation-callback
            // slot; the field stays translatable through `true` (see the
            // status file).
            FieldDef::char("name").string("Name").translate(true),
            FieldDef::many2many("user_ids", "res.users", "", "", "")
                .string("Recipients")
                .help("Users having already received this tip"),
            FieldDef::html("tip_description").string("Tip description").translate(true).sanitize(false),
            FieldDef::many2one("group_id", "res.groups")
                .string("Authorized Group")
                .default("_default_group_id"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // The `default=lambda self: self.env.ref('base.group_user')` of
            // `group_id` (digest_tip.py:22), as the named default method of the
            // port (contract §13).
            Method::new("_default_group_id", _default_group_id).model(),
        ]
    }
}

method! {
    /// The `default=lambda self: self.env.ref('base.group_user')` of
    /// `group_id` (digest_tip.py:22).
    pub(crate) async fn _default_group_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let group = recs
            .env()
            .ref_("base.group_user", true)
            .await?
            .ok_or_else(|| OdooError::missing("base.group_user"))?;
        Ok(Ret::Value(super::digest_digest::id_or_false(&group)?))
    }
}

/// The classes of this unit file, for `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(DigestTip)]
}
