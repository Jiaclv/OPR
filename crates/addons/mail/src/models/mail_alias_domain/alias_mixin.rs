//! Port of `odoo/addons/mail/models/mail_alias_mixin.py` (unit
//! mail-mdl-mail_alias_domain): `MailAliasMixin` (`mail.alias.mixin`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;

use super::{call_value, db_id, record_companies, ret_records};

/// `class MailAliasMixin(models.AbstractModel)` (mail_alias_mixin.py:10): a
/// mixin for models that inherits mail.alias to have a one-to-one relation
/// between the model and its alias.
///
/// The `alias_name` / `alias_defaults` fields are declared in Python with
/// `inherited=True` (a redeclaration of the `_inherits`-provided fields); the
/// port's registry copies the `mail.alias` fields down itself, so the
/// redeclarations are dropped (see the unit status file). The `init_storage`
/// attribute of `alias_id` (queueing `_init_column_alias_id` as a post-init
/// function) has no `FieldDef` parameter; the method below is ported and
/// registered but its scheduling is left to the integrator.
pub struct MailAliasMixin;

impl ModelDef for MailAliasMixin {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            // _inherit = ['mail.alias.mixin.optional']
            inherit: vec!["mail.alias.mixin.optional".to_string()],
            ..ModelMeta::new("mail.alias.mixin") // _name
        }
        .inherits(&[("mail.alias", "alias_id")]) // _inherits = {'mail.alias': 'alias_id'}
        .description("Email Aliases Mixin") // _description
        .abstract_() // models.AbstractModel
        // Python also sets `_check_inherits_access = False`; the port's
        // `ModelMeta` has no such attribute (see the status file).
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // Python: `alias_id = fields.Many2one(required=True, index=True,
            //          init_storage=lambda model: model.pool.post_init(model._init_column_alias_id))`
            // — the comodel is completed from `_inherits` at setup; the port
            // writes the resolved value.
            FieldDef::many2one("alias_id", "mail.alias").required(true).index(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_require_new_alias", _require_new_alias),
            Method::new("_init_column_alias_id", _init_column_alias_id),
        ]
    }
}

method! {
    /// `_require_new_alias(self, record_vals)` (mail_alias_mixin.py:29):
    /// alias_id field is always required, due to inherits.
    pub async fn _require_new_alias(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_vals: Value = p.get("record_vals", Value::Null)?;
        p.done()?;
        let _ = recs;
        // Python: `return not record_vals.get('alias_id')`
        Ok(Ret::Value(Value::from(!record_vals.get("alias_id").is_some_and(Value::is_truthy))))
    }
}

method! {
    /// `_init_column_alias_id(self)` (mail_alias_mixin.py:33): as 'mail.alias'
    /// records refer to 'ir.model' records, create aliases after the
    /// reflection of models — both self and the alias model must be present in
    /// 'ir.model'.
    ///
    /// Python queues this method through the `init_storage` attribute of
    /// `alias_id` (`model.pool.post_init(...)`); the port has no field-setup
    /// hook for it (see the unit status file).
    pub async fn _init_column_alias_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python:
        //   child_ctx = {'active_test': False, 'prefetch_fields': False}
        //   child_model = self.sudo().with_context(child_ctx)
        let child_model = recs.sudo(true).with_context(vals! {"active_test": false, "prefetch_fields": false});
        for record in child_model.search(&v!([v!(["alias_id", "=", false])]), 0, None, None).await?.iter() {
            // create the alias associated with its company if one exists, and
            // link it to the current record
            // Python: `record_company = record._mail_get_companies()[record.id]`
            let record_id = db_id(&record.id()?)?;
            let record_company = record_companies(&record)
                .await?
                .into_iter()
                .find(|(id, _)| *id == record_id)
                .map(|(_, company)| company)
                .ok_or_else(|| OdooError::internal(format!("_mail_get_companies has no company for {record_id}")))?;
            // Python: `alias = self.env['mail.alias'].sudo().with_company(record_company)
            //          .create(record._alias_get_creation_values())`
            let creation_values = call_value(&record, "_alias_get_creation_values", &[], &Object::new()).await?;
            let alias_model = recs.model("mail.alias").sudo(true).with_company(&record_company).await?;
            let alias = ret_records(
                alias_model
                    .call("create", &[v!([Value::Object(Object::from_value(&creation_values)?)])], &Object::new())
                    .await?,
                &alias_model,
                "mail.alias.create",
            )?;
            // Python: `record.with_context(mail_notrack=True).alias_id = alias`
            record
                .with_context(vals! {"mail_notrack": true})
                .set("alias_id", Value::Int(db_id(&alias.id()?)?))
                .await?;
            // Python: `_logger.info('Mail alias created for %s %s (id %s)',
            //                      record._name, record.display_name, record.id)`
            odoo::logging::Logger::new("odoo.addons.mail.models.mail_alias_mixin").info(format!(
                "Mail alias created for {} {} (id {})",
                record.model_name(),
                record.get("display_name").await?.to_string(),
                db_id(&record.id()?)?,
            ));
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = MailAliasMixin;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.alias.mixin"));
        assert_eq!(meta.description.as_deref(), Some("Email Aliases Mixin"));
        assert!(meta.abstract_);
        // _inherit = ['mail.alias.mixin.optional']
        assert_eq!(meta.inherit, vec!["mail.alias.mixin.optional".to_string()]);
        // _inherits = {'mail.alias': 'alias_id'}
        assert_eq!(meta.inherits.len(), 1);
        assert_eq!(meta.inherits[0], ("mail.alias".to_string(), "alias_id".to_string()));
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailAliasMixin.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["alias_id"]);
        // alias_id = fields.Many2one(required=True, index=True) — the comodel
        // is completed from _inherits at setup
        let alias_id = &fields[0];
        assert_eq!(alias_id.ty, odoo_orm::fields::FieldType::Many2one);
        assert_eq!(alias_id.comodel(), Some("mail.alias"));
        assert_eq!(alias_id.required, Some(true));
        assert_eq!(alias_id.index, Some(odoo_orm::fields::IndexSpec::BTree));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailAliasMixin.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_require_new_alias", "_init_column_alias_id"]);
    }
}
