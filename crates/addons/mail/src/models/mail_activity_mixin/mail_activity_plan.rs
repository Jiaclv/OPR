//! Port of `odoo/addons/mail/models/mail_activity_plan.py` (unit
//! mail-mdl-mail_activity_mixin): `MailActivityPlan` (`mail.activity.plan`).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::ret_value;

/// `class MailActivityPlan(models.Model)` (mail_activity_plan.py:6).
pub struct MailActivityPlan;

impl ModelDef for MailActivityPlan {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.activity.plan") // _name
            .description("Activity Plan")     // _description
            .order("id DESC")                 // _order
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name").required(true),
            FieldDef::many2one("company_id", "res.company"),
            FieldDef::one2many("template_ids", "mail.activity.plan.template", "plan_id")
                .string("Activities")
                .copy(true),
            FieldDef::boolean("active").default(v!(true)),
            FieldDef::many2one("res_model_id", "ir.model")
                .string("Applies to")
                .compute("_compute_res_model_id")
                .compute_sudo(true)
                .ondelete("cascade")
                .precompute(true)
                .readonly(false)
                .required(true)
                .store(true),
            FieldDef::selection("res_model", SelectionSpec::Method("_get_model_selection"))
                .string("Model")
                .required(true)
                .help(
                    "Specify a model if the activity should be specific to a model \
                     and not available when managing activities for other models.",
                ),
            FieldDef::integer("steps_count").compute("_compute_steps_count"),
            FieldDef::boolean("has_user_on_demand")
                .string("Has on demand responsible")
                .compute("_compute_has_user_on_demand"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_model_selection", _get_model_selection),
            // @api.depends('res_model')
            Method::new("_compute_res_model_id", _compute_res_model_id).depends(&["res_model"]),
            // @api.constrains('res_model')
            Method::new("_check_res_model_compatibility_with_templates", _check_res_model_compatibility_with_templates)
                .constrains(&["res_model"]),
            // @api.depends('template_ids')
            Method::new("_compute_steps_count", _compute_steps_count).depends(&["template_ids"]),
            // @api.depends('template_ids.responsible_type')
            Method::new("_compute_has_user_on_demand", _compute_has_user_on_demand)
                .depends(&["template_ids.responsible_type"]),
        ]
    }
}

method! {
    /// `_get_model_selection(self)` (mail_activity_plan.py:11): the selection
    /// of the models using activities.
    pub async fn _get_model_selection(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.env['ir.model'].sudo().search(
        //          ['&', ('is_mail_activity', '=', True), ('transient', '=', False)])`
        let models = recs
            .model("ir.model")
            .sudo(true)
            .search(
                &v!([v!("&"), v!(["is_mail_activity", "=", true]), v!(["transient", "=", false])]),
                0,
                None,
                None,
            )
            .await?;
        let mut selection = Vec::with_capacity(models.len());
        for model in models.iter() {
            // Python: `(model.model, model.name)`
            selection.push((model.get("model").await?.to_string(), model.get("name").await?.to_string()));
        }
        Ok(Ret::Value(Value::from_vec(
            selection.into_iter().map(|(value, label)| v!([value, label])).collect::<Vec<_>>(),
        )))
    }
}

method! {
    /// `_compute_res_model_id(self)` (mail_activity_plan.py:36),
    /// `@api.depends('res_model')`.
    pub async fn _compute_res_model_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for plan in recs.iter() {
            let res_model = plan.get("res_model").await?;
            if res_model.is_truthy() {
                // New records may not have the required "res_model" field set
                // yet (in onchange)
                // Python: `plan.res_model_id = self.env['ir.model']._get_id(plan.res_model)`
                let model_id = ret_value(
                    recs.model("ir.model").call("_get_id", &[res_model], &Object::new()).await?,
                    "ir.model._get_id",
                )?;
                plan.set("res_model_id", model_id).await?;
            } else {
                plan.set("res_model_id", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_res_model_compatibility_with_templates(self)` (mail_activity_plan.py:45),
    /// `@api.constrains('res_model')`.
    pub async fn _check_res_model_compatibility_with_templates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.template_ids._check_activity_type_res_model()` — the
        // method of `mail.activity.plan.template` (this unit, dispatched
        // dynamically like the Python does)
        recs.recs("template_ids").await?.call("_check_activity_type_res_model", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_steps_count(self)` (mail_activity_plan.py:50),
    /// `@api.depends('template_ids')`.
    pub async fn _compute_steps_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for plan in recs.iter() {
            // Python: `plan.steps_count = len(plan.template_ids)`
            plan.set("steps_count", plan.recs("template_ids").await?.len() as i64).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_has_user_on_demand(self)` (mail_activity_plan.py:55),
    /// `@api.depends('template_ids.responsible_type')`.
    pub async fn _compute_has_user_on_demand(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.has_user_on_demand = False`
        for plan in recs.iter() {
            plan.set("has_user_on_demand", Value::Bool(false)).await?;
        }
        // Python: `for plan in self.filtered('template_ids'): ...`
        let with_templates = recs.filtered_field("template_ids").await?;
        for plan in with_templates.iter() {
            // Python: `plan.has_user_on_demand = any(
            //          template.responsible_type == 'on_demand' for template in plan.template_ids)`
            let mut has_user_on_demand = false;
            for template in plan.recs("template_ids").await?.iter() {
                if template.get("responsible_type").await? == v!("on_demand") {
                    has_user_on_demand = true;
                    break;
                }
            }
            plan.set("has_user_on_demand", Value::Bool(has_user_on_demand)).await?;
        }
        Ok(Ret::None)
    }
}

/// The classes of this Python file, in the file order.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailActivityPlan)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_fields_match_the_python_definitions() {
        let plan = MailActivityPlan;
        assert_eq!(plan.module(), "mail");
        let meta = plan.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.activity.plan"));
        assert_eq!(meta.description.as_deref(), Some("Activity Plan"));
        assert_eq!(meta.order.as_deref(), Some("id DESC"));

        let fields = plan.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name", "company_id", "template_ids", "active", "res_model_id", "res_model",
                "steps_count", "has_user_on_demand",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // name = fields.Char('Name', required=True)
        assert_eq!(field("name").required, Some(true));
        // template_ids: one2many(plan.template, plan_id), copy=True
        let template_ids = field("template_ids");
        assert_eq!(template_ids.comodel(), Some("mail.activity.plan.template"));
        assert_eq!(template_ids.copy, Some(true));
        // res_model_id: compute_sudo, precompute, required, stored, writable
        let res_model_id = field("res_model_id");
        assert_eq!(res_model_id.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_res_model_id"));
        assert_eq!(res_model_id.compute_sudo, Some(true));
        assert_eq!(res_model_id.precompute, Some(true));
        assert_eq!(res_model_id.required, Some(true));
        assert_eq!(res_model_id.store, Some(true));
        assert_eq!(res_model_id.readonly, Some(false));
        // res_model: the dynamic selection method
        let res_model = field("res_model");
        match &res_model.args {
            odoo_orm::fields::FieldArgs::Selection { selection, .. } => {
                assert_eq!(
                    selection.clone().map(|s| match s {
                        SelectionSpec::Method(name) => name.to_string(),
                        _ => "<static>".to_string(),
                    }),
                    Some("_get_model_selection".to_string()),
                );
            }
            _ => panic!("res_model is a selection"),
        }
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailActivityPlan.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_get_model_selection",
                "_compute_res_model_id",
                "_check_res_model_compatibility_with_templates",
                "_compute_steps_count",
                "_compute_has_user_on_demand",
            ]
        );
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        // @api.constrains('res_model')
        assert_eq!(flags_of("_check_res_model_compatibility_with_templates").constrains, vec!["res_model"]);
        // @api.depends('template_ids.responsible_type')
        assert_eq!(flags_of("_compute_has_user_on_demand").depends, vec!["template_ids.responsible_type"]);
    }

    #[test]
    fn test_defs_lists_the_plan() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(names, vec![Some("mail.activity.plan".to_string())]);
    }
}
