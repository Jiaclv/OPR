//! Port of the `MailFollowers` model of
//! `odoo/addons/mail/models/mail_followers.py` (unit mail-mdl-mail_followers):
//! the model description (`mail.followers`), `_compute_display_name` and the
//! Store hook `_store_follower_fields`. The other methods of the class live in
//! the sibling modules `recipients` (the data queries) and `subscription`
//! (the follower insert/update helpers).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;

/// `class MailFollowers(models.Model)` (mail_followers.py:10): mail_followers
/// holds the data related to the follow mechanism inside Odoo. Partners can
/// choose to follow documents (records) of any kind that inherits from
/// mail.thread. Following documents allow to receive notifications for new
/// messages. A subscription is characterized by:
///
/// - `res_model`: model of the followed objects
/// - `res_id`: ID of resource (may be 0 for every objects)
pub struct MailFollowers;

impl ModelDef for MailFollowers {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.followers")                // _name
            .description("Document Follower")            // _description
            // `_log_access = True` is the default.
            .sql_constraint(SqlConstraint::new(
                // `_mail_followers_res_partner_res_model_id_uniq = models.Constraint(...)`
                // (the attribute name is the constraint name, `__set_name__`)
                "_mail_followers_res_partner_res_model_id_uniq",
                "unique(res_model,res_id,partner_id)",
                "Error, a partner cannot follow twice the same object.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // Note. There is no integrity check on model names for performance
            // reasons. However, followers of unlinked models are deleted by
            // models themselves (see 'ir.model' inheritance).
            FieldDef::char("res_model").string("Related Document Model Name").required(true).index(true),
            FieldDef::many2one_reference("res_id")
                .string("Related Document ID")
                .index(true)
                .help("Id of the followed resource")
                .model_field("res_model"),
            FieldDef::many2one("partner_id", "res.partner")
                .string("Related Partner")
                .index(true)
                .ondelete("cascade")
                .required(true),
            FieldDef::many2many("subtype_ids", "mail.message.subtype", "", "", "")
                .string("Subtype")
                .help("Message subtypes followed, meaning subtypes that will be pushed onto the user's Wall."),
            FieldDef::char("name").string("Name").related("partner_id.name"),
            FieldDef::char("email").string("Email").related("partner_id.email"),
            FieldDef::boolean("is_active").string("Is Active").related("partner_id.active"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends("partner_id") — an override of the base method.
            Method::new("_compute_display_name", _compute_display_name).depends(&["partner_id"]),
            Method::new("_get_mail_doc_to_followers", super::recipients::_get_mail_doc_to_followers).model(),
            Method::new(
                "_get_recipient_data",
                super::recipients::_get_recipient_data,
            ),
            Method::new("_get_subscription_data", super::subscription::_get_subscription_data),
            Method::new("_insert_followers", super::subscription::_insert_followers),
            Method::new("_add_default_followers", super::subscription::_add_default_followers),
            Method::new("_add_followers", super::subscription::_add_followers),
            Method::new("_store_follower_fields", _store_follower_fields),
        ]
    }
}

method! {
    /// `_compute_display_name(self)` (mail_followers.py:45),
    /// `@api.depends("partner_id")`.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for follower in recs.iter() {
            // sudo: res.partner - can read partners of accessible followers, in particular allows
            // by-passing multi-company ACL for portal partners
            let display_name = follower.recs("partner_id").await?.sudo(true).get("display_name").await?;
            follower.set("display_name", display_name).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_store_follower_fields(self, res)` (mail_followers.py:530): the fields
    /// the discuss `Store` reads on a follower.
    ///
    // TODO(port): the body needs `mail.tools.discuss.Store.FieldList`, not
    // ported yet (mail tools unit); the `res` parameter will then carry the
    // field list instead of a plain value.
    pub async fn _store_follower_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        todo!("TODO(port): mail_followers.py:530 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::{FieldArgs, IndexSpec};

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = MailFollowers;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.followers"));
        assert_eq!(meta.description.as_deref(), Some("Document Follower"));
        assert!(meta.log_access);
        // the unique constraint of the Python `models.Constraint`
        assert_eq!(meta.sql_constraints.len(), 1);
        let constraint = &meta.sql_constraints[0];
        assert_eq!(constraint.name, "_mail_followers_res_partner_res_model_id_uniq");
        assert_eq!(constraint.definition, "unique(res_model,res_id,partner_id)");
        assert_eq!(constraint.message, "Error, a partner cannot follow twice the same object.");
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailFollowers.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["res_model", "res_id", "partner_id", "subtype_ids", "name", "email", "is_active"]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // res_model: Char('Related Document Model Name', required=True, index=True)
        let res_model = field("res_model");
        assert_eq!(res_model.ty, FieldType::Char);
        assert_eq!(res_model.string.as_deref(), Some("Related Document Model Name"));
        assert_eq!(res_model.required, Some(true));
        assert_eq!(res_model.index, Some(IndexSpec::BTree));
        // res_id: Many2oneReference(..., index=True, model_field='res_model')
        let res_id = field("res_id");
        assert_eq!(res_id.ty, FieldType::Many2oneReference);
        assert_eq!(res_id.index, Some(IndexSpec::BTree));
        assert_eq!(res_id.help.as_deref(), Some("Id of the followed resource"));
        let FieldArgs::Many2oneReference { model_field } = &res_id.args else {
            panic!("res_id is a Many2oneReference");
        };
        assert_eq!(model_field.as_deref(), Some("res_model"));
        // partner_id: Many2one('res.partner', index=True, ondelete='cascade', required=True)
        let partner_id = field("partner_id");
        assert_eq!(partner_id.comodel(), Some("res.partner"));
        let FieldArgs::Many2one { ondelete, .. } = &partner_id.args else {
            panic!("partner_id is a Many2one");
        };
        assert_eq!(ondelete.as_deref(), Some("cascade"));
        assert_eq!(partner_id.required, Some(true));
        // subtype_ids: Many2many('mail.message.subtype')
        let subtype_ids = field("subtype_ids");
        assert_eq!(subtype_ids.comodel(), Some("mail.message.subtype"));
        assert_eq!(
            subtype_ids.help.as_deref(),
            Some("Message subtypes followed, meaning subtypes that will be pushed onto the user's Wall.")
        );
        // the related fields
        assert_eq!(field("name").related.as_deref(), Some("partner_id.name"));
        assert_eq!(field("email").related.as_deref(), Some("partner_id.email"));
        assert_eq!(field("is_active").related.as_deref(), Some("partner_id.active"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailFollowers.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_display_name",
                "_get_mail_doc_to_followers",
                "_get_recipient_data",
                "_get_subscription_data",
                "_insert_followers",
                "_add_default_followers",
                "_add_followers",
                "_store_follower_fields",
            ]
        );
        // @api.depends("partner_id")
        let compute = methods.iter().find(|m| m.name == "_compute_display_name").unwrap();
        assert_eq!(compute.flags.depends, vec!["partner_id"]);
        // @api.model
        let doc_to_followers = methods.iter().find(|m| m.name == "_get_mail_doc_to_followers").unwrap();
        assert!(doc_to_followers.flags.model);
    }
}
