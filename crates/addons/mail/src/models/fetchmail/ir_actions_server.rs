//! Port of `odoo/addons/mail/models/ir_actions_server.py` (unit
//! mail-mdl-fetchmail): the `ir.actions.server` redefinition inheriting
//! `mail.thread` and `mail.activity.mixin` — the tracked fields, the
//! mail/activity states of the server actions and their runners.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldArgs, FieldDef, MethodSpec, SelectionSpec};
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;
use odoo_tools::date_utils::RelativeDelta;
use odoo_orm::fields_temporal::date_context_today;

use super::{call_value, ids_of_value, id_or_false, rec_ids_value, registry_is_descendant};

/// `class IrActionsServer(models.Model)` (ir_actions_server.py:8): add
/// mail.thread related options in server actions —
/// `_name = 'ir.actions.server'`,
/// `_inherit = ['ir.actions.server', 'mail.thread', 'mail.activity.mixin']`.
pub struct IrActionsServer;

impl ModelDef for IrActionsServer {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec![
                "ir.actions.server".to_string(),
                "mail.thread".to_string(),
                "mail.activity.mixin".to_string(),
            ],
            ..ModelMeta::new("ir.actions.server").description("Server Action")
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // the tracking redeclarations of the base fields: the port resets
            // the type-specific slots, so the merge keeps the inherited ones
            super::tracked(FieldDef::char("name")),
            super::tracked(FieldDef::many2one("model_id", "ir.model")),
            super::tracked(FieldDef::many2one("crud_model_id", "ir.model")),
            super::tracked(FieldDef::many2one("link_field_id", "ir.model.fields")),
            super::tracked(FieldDef::char("update_path")),
            super::tracked(FieldDef::text("value")),
            super::tracked(FieldDef::selection("evaluation_type", SelectionSpec::Static(Vec::new()))),
            super::tracked(FieldDef::char("webhook_url")),
            state_field(),
            // Followers
            FieldDef::selection(
                "followers_type",
                SelectionSpec::Static(vec![
                    ("specific".to_string(), "Specific Followers".to_string()),
                    ("generic".to_string(), "Dynamic Followers".to_string()),
                ]),
            )
            .help(
                "\n            - Specific Followers: select specific contacts to add/remove from record's followers.\n\
                 \x20           - Dynamic Followers: all contacts of the chosen record's field will be added/removed from followers.\n\
                 \x20       ",
            )
            .string("Followers Type")
            .compute("_compute_followers_type")
            .readonly(false)
            .store(true),
            FieldDef::char("followers_partner_field_name")
                .string("Followers Field")
                .compute("_compute_followers_info")
                .readonly(false)
                .store(true),
            FieldDef::many2many("partner_ids", "res.partner", "", "", "")
                .compute("_compute_followers_info")
                .readonly(false)
                .store(true),
            FieldDef::many2many("subtype_ids", "mail.message.subtype", "", "", "")
                .string("Subscriptions")
                .default(MethodSpec::Name("_default_subtype_ids"))
                .readonly(false)
                .store(true),
            // Message Post
            FieldDef::many2one("template_id", "mail.template")
                .string("Mail Template")
                .domain("[('model_id', '=', model_id)]")
                .compute("_compute_template_id")
                .ondelete("set null")
                .readonly(false)
                .store(true),
            FieldDef::boolean("mail_post_autofollow")
                .string("Subscribe Recipients")
                .compute("_compute_mail_post_autofollow")
                .readonly(false)
                .store(true),
            // Log note
            FieldDef::html("log_note_note")
                .string("Internal Note")
                .translate(true)
                .compute("_compute_log_note_note")
                .readonly(false)
                .store(true),
            // Next Activity: plan-based
            FieldDef::boolean("has_activity_plans").compute("_compute_has_activity_plans"),
            FieldDef::many2one("activity_plan_id", "mail.activity.plan")
                .string("Activity Plan")
                .domain("['|', ('res_model', '=', False), ('res_model', '=', model_name)]")
                .compute("_compute_activity_plan_id")
                .readonly(false)
                .store(true),
            FieldDef::boolean("activity_plan_has_user_on_demand").related("activity_plan_id.has_user_on_demand"),
            // Next Activity: activity-based
            // `related=False` and `search=False` only reset inherited
            // parameters to their default — the port leaves them unset
            FieldDef::many2one("activity_type_id", "mail.activity.type")
                .string("Activity Type")
                .domain("['|', ('res_model', '=', False), ('res_model', '=', model_name)]")
                .compute("_compute_activity_type_id")
                .readonly(false)
                .store(true)
                .ondelete("restrict"),
            FieldDef::char("activity_summary").string("Summary").readonly(false).store(true),
            FieldDef::html("activity_note").string("Note").readonly(false).store(true),
            // Next Activity: common
            FieldDef::integer("activity_date_deadline_range")
                .string("Due In")
                .compute("_compute_activity_date_deadline_range")
                .readonly(false)
                .store(true),
            FieldDef::selection(
                "activity_date_deadline_range_type",
                SelectionSpec::Static(vec![
                    ("days".to_string(), "Days".to_string()),
                    ("weeks".to_string(), "Weeks".to_string()),
                    ("months".to_string(), "Months".to_string()),
                ]),
            )
            .string("Due type")
            .compute("_compute_activity_date_deadline_range_type")
            .readonly(false)
            .store(true),
            FieldDef::selection(
                "activity_user_type",
                SelectionSpec::Static(vec![
                    ("specific".to_string(), "Specific User".to_string()),
                    ("role".to_string(), "Specific Role".to_string()),
                    ("generic".to_string(), "Dynamic User".to_string()),
                ]),
            )
            .string("User Type")
            .compute("_compute_activity_user_type")
            .readonly(false)
            .store(true)
            .help("Use 'Specific User' to always assign the same user on the next activity. Use 'Dynamic User' to specify the field name of the user to choose on the record."),
            FieldDef::many2one("activity_user_id", "res.users")
                .string("Responsible")
                .compute("_compute_activity_user_id")
                .readonly(false)
                .store(true),
            FieldDef::char("activity_user_field_name")
                .string("User Field")
                .compute("_compute_activity_user_field_name")
                .readonly(false)
                .store(true),
            FieldDef::many2one("activity_role_id", "res.role")
                .string("Responsible Role")
                .ondelete("restrict")
                .compute("_compute_activity_role_id")
                .readonly(false)
                .store(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_name_depends", _name_depends),
            Method::new("_generate_action_name", _generate_action_name),
            // @api.constrains('activity_plan_id', 'activity_type_id')
            Method::new("_check_activity_plan_and_type", _check_activity_plan_and_type)
                .constrains(&["activity_plan_id", "activity_type_id"]),
            // @api.depends('state')
            Method::new("_compute_available_model_ids", _compute_available_model_ids).depends(&["state"]),
            // @api.depends('model_id', 'state')
            Method::new("_compute_template_id", _compute_template_id).depends(&["model_id", "state"]),
            // @api.depends('state')
            Method::new("_compute_mail_post_autofollow", _compute_mail_post_autofollow).depends(&["state"]),
            // @api.depends('state')
            Method::new("_compute_log_note_note", _compute_log_note_note).depends(&["state"]),
            // @api.depends('model_id', 'state')
            Method::new("_compute_followers_type", _compute_followers_type).depends(&["model_id", "state"]),
            // @api.depends('followers_type')
            Method::new("_compute_followers_info", _compute_followers_info).depends(&["followers_type"]),
            // @api.depends('model_id')
            Method::new("_compute_has_activity_plans", _compute_has_activity_plans).depends(&["model_id"]),
            // @api.depends('model_id', 'state')
            Method::new("_compute_activity_plan_id", _compute_activity_plan_id).depends(&["model_id", "state"]),
            // @api.onchange('activity_plan_id')
            Method::new("_onchange_activity_plan_id", _onchange_activity_plan_id).onchange(&["activity_plan_id"]),
            // @api.depends('model_id', 'state')
            Method::new("_compute_activity_type_id", _compute_activity_type_id).depends(&["model_id", "state"]),
            // @api.onchange('activity_type_id')
            Method::new("_onchange_activity_type_id", _onchange_activity_type_id).onchange(&["activity_type_id"]),
            // @api.depends('state')
            Method::new("_compute_activity_date_deadline_range", _compute_activity_date_deadline_range)
                .depends(&["state"]),
            // @api.depends('state')
            Method::new("_compute_activity_date_deadline_range_type", _compute_activity_date_deadline_range_type)
                .depends(&["state"]),
            // @api.depends('activity_plan_id')
            Method::new("_compute_activity_user_type", _compute_activity_user_type).depends(&["activity_plan_id"]),
            // @api.depends('activity_user_type')
            Method::new("_compute_activity_user_id", _compute_activity_user_id).depends(&["activity_user_type"]),
            // @api.depends('activity_user_type')
            Method::new("_compute_activity_role_id", _compute_activity_role_id).depends(&["activity_user_type"]),
            // @api.depends('model_id', 'activity_user_type')
            Method::new("_compute_activity_user_field_name", _compute_activity_user_field_name)
                .depends(&["model_id", "activity_user_type"]),
            // @api.model
            Method::new("_warning_depends", _warning_depends).model(),
            Method::new("_get_warning_messages", _get_warning_messages),
            Method::new("_run_action_followers_multi", _run_action_followers_multi),
            Method::new("_run_action_remove_followers_multi", _run_action_remove_followers_multi),
            Method::new("_is_recompute", _is_recompute),
            Method::new("_run_action_log_note_multi", _run_action_log_note_multi),
            Method::new("_run_action_mail_post_multi", _run_action_mail_post_multi),
            Method::new("_run_action_next_activity_multi", _run_action_next_activity_multi),
            // @api.model
            Method::new("_get_eval_context", _get_eval_context).model(),
            // the `default=lambda self: self.env.ref('mail.mt_comment').ids`
            // of `subtype_ids`
            Method::new("_default_subtype_ids", _default_subtype_ids).model(),
        ]
    }
}

/// `state = fields.Selection(tracking=True, selection_add=[('next_activity',
/// 'Create Activity'), ('mail_post', 'Send Message'), ('log_note', 'Log
/// Note'), ('followers', 'Add Followers'), ('remove_followers', 'Remove
/// Followers'), ('code',)], ondelete={...})`: the extension adds the five new
/// options after the base ones (the bare `('code',)` keeps the base label)
/// and marks the new ones cascade; the port leaves the inherited `selection`
/// slot unset so the merge keeps the base one.
fn state_field() -> FieldDef {
    let mut field = FieldDef::selection("state", SelectionSpec::Static(Vec::new()));
    field.args = FieldArgs::Selection {
        selection: None,
        selection_add: Some(vec![
            ("next_activity".to_string(), Some("Create Activity".to_string())),
            ("mail_post".to_string(), Some("Send Message".to_string())),
            ("log_note".to_string(), Some("Log Note".to_string())),
            ("followers".to_string(), Some("Add Followers".to_string())),
            ("remove_followers".to_string(), Some("Remove Followers".to_string())),
            ("code".to_string(), None),
        ]),
        order_by_key: None,
        validate: None,
        ondelete: Some(vec![
            ("mail_post".to_string(), "cascade".to_string()),
            ("log_note".to_string(), "cascade".to_string()),
            ("followers".to_string(), "cascade".to_string()),
            ("remove_followers".to_string(), "cascade".to_string()),
            ("next_activity".to_string(), "cascade".to_string()),
        ]),
    };
    // `tracking=True`: the slot is set directly, the selection_add/ondelete
    // arguments above must survive
    field.tracking = Some(odoo_orm::fields::TrackingSpec::Tracked);
    field
}

odoo_orm::method! {
    /// `_name_depends(self)` (ir_actions_server.py:127): the fields the
    /// automated action name depends on.
    pub(super) async fn _name_depends(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let Ret::Value(base_depends) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal("ir.actions.server._name_depends did not return a list"));
        };
        let mut depends = base_depends.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        depends.push(v!("template_id"));
        depends.push(v!("activity_type_id"));
        depends.push(v!("activity_plan_id"));
        Ok(Ret::Value(Value::from_vec(depends)))
    }
}

odoo_orm::method! {
    /// `_generate_action_name(self)` (ir_actions_server.py:130): the
    /// mail/activity specific automated names, then the base one.
    pub(super) async fn _generate_action_name(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.ensure_one()?;
        let state = recs.get("state").await?;
        let template_id = recs.recs("template_id").await?;
        if state == v!("mail_post") && !template_id.is_empty() {
            // _('Send %(template_name)s', template_name=self.template_id.name)
            let template_name = template_id.get("name").await?.to_string();
            return Ok(Ret::Value(v!(format!("Send {template_name}"))));
        }
        let activity_type_id = recs.recs("activity_type_id").await?;
        let activity_plan_id = recs.recs("activity_plan_id").await?;
        if state == v!("next_activity") && !activity_type_id.is_empty() {
            let activity_name = activity_type_id.get("name").await?.to_string();
            return Ok(Ret::Value(v!(format!("Create {activity_name}"))));
        }
        if state == v!("next_activity") && !activity_plan_id.is_empty() {
            let activity_plan_name = activity_plan_id.get("name").await?.to_string();
            return Ok(Ret::Value(v!(format!("Plan activities: {activity_plan_name}"))));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `_check_activity_plan_and_type(self)` (ir_actions_server.py:141),
    /// `@api.constrains('activity_plan_id', 'activity_type_id')`.
    pub(super) async fn _check_activity_plan_and_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let with_next_activity = recs
            .filtered(|action| {
                Box::pin(async move { Ok(action.get("state").await? == v!("next_activity")) })
            })
            .await?;
        for action in with_next_activity.iter() {
            let has_plan = !action.recs("activity_plan_id").await?.is_empty();
            let has_type = !action.recs("activity_type_id").await?.is_empty();
            if has_plan && has_type {
                return Err(OdooError::validation(
                    "You cannot set both an activity type and an activity plan on a server action.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_available_model_ids(self)` (ir_actions_server.py:147),
    /// `@api.depends('state')`: the mail-thread states need mail thread models,
    /// `mail_post` only needs a non-abstract model; the rest goes to the base
    /// computation.
    pub(super) async fn _compute_available_model_ids(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let mail_thread_based = recs
            .filtered(|action| {
                Box::pin(async move {
                    let state = action.get("state").await?.to_string();
                    Ok(matches!(state.as_str(), "log_note" | "followers" | "remove_followers" | "next_activity"))
                })
            })
            .await?;
        let mut to_super = recs.clone();
        // logging a note needs a mail.thread (its method _message_log)
        // while sending an email with a template only needs a non-abstract model
        // Do that sorting here
        if !mail_thread_based.is_empty() {
            let mail_models = recs
                .model("ir.model")
                .search(
                    &v!([v!(["is_mail_thread", "=", true]), v!(["transient", "=", false])]),
                    0,
                    None,
                    None,
                )
                .await?;
            let mail_model_ids = Value::from_vec(mail_models.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>());
            for action in mail_thread_based.iter() {
                action.set("available_model_ids", mail_model_ids.clone()).await?;
            }
            to_super = to_super.difference(&mail_thread_based)?;
        }
        let need_non_abstract_model = recs
            .filtered(|action| {
                Box::pin(async move { Ok(action.get("state").await? == v!("mail_post")) })
            })
            .await?;
        // Early mirror for mail_template._get_non_abstract_models_domain
        if !need_non_abstract_model.is_empty() {
            let models = recs
                .model("ir.model")
                .search(&v!([v!(["abstract", "=", false])]), 0, None, None)
                .await?;
            let model_ids = Value::from_vec(models.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>());
            for action in need_non_abstract_model.iter() {
                action.set("available_model_ids", model_ids.clone()).await?;
            }
            to_super = to_super.difference(&need_non_abstract_model)?;
        }
        // Python: `super(IrActionsServer, to_super)._compute_available_model_ids()`
        cx.call_super(&to_super, args, kwargs).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_template_id(self)` (ir_actions_server.py:172),
    /// `@api.depends('model_id', 'state')`.
    pub(super) async fn _compute_template_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let to_reset = recs
            .filtered(|action| {
                Box::pin(async move {
                    if action.get("state").await? != v!("mail_post") {
                        return Ok(true);
                    }
                    let model_id = action.recs("model_id").await?;
                    let template_model_id = action.recs("template_id").await?.recs("model_id").await?;
                    Ok(model_id != template_model_id)
                })
            })
            .await?;
        if !to_reset.is_empty() {
            to_reset.set("template_id", Value::Bool(false)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_mail_post_autofollow(self)` (ir_actions_server.py:181),
    /// `@api.depends('state')`.
    pub(super) async fn _compute_mail_post_autofollow(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let to_reset = recs
            .filtered(|action| {
                Box::pin(async move { Ok(action.get("state").await? != v!("mail_post")) })
            })
            .await?;
        to_reset.set("mail_post_autofollow", Value::Bool(false)).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_log_note_note(self)` (ir_actions_server.py:186),
    /// `@api.depends('state')`.
    pub(super) async fn _compute_log_note_note(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let to_reset = recs
            .filtered(|action| {
                Box::pin(async move { Ok(action.get("state").await? != v!("log_note")) })
            })
            .await?;
        to_reset.set("log_note_note", Value::Bool(false)).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_followers_type(self)` (ir_actions_server.py:191),
    /// `@api.depends('model_id', 'state')`.
    pub(super) async fn _compute_followers_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let to_reset = recs
            .filtered(|action| {
                Box::pin(async move {
                    // Python: `not act.model_id or act.state not in ['followers', 'remove_followers']`
                    let has_model = !action.recs("model_id").await?.is_empty();
                    let state = action.get("state").await?.to_string();
                    Ok(!has_model || !matches!(state.as_str(), "followers" | "remove_followers"))
                })
            })
            .await?;
        to_reset.set("followers_type", Value::Bool(false)).await?;
        let to_default = recs
            .difference(&to_reset)?
            .filtered(|action| {
                Box::pin(async move { Ok(!action.get("followers_type").await?.is_truthy()) })
            })
            .await?;
        to_default.set("followers_type", v!("specific")).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_followers_info(self)` (ir_actions_server.py:198),
    /// `@api.depends('followers_type')`.
    pub(super) async fn _compute_followers_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        for action in recs.iter() {
            let followers_type = action.get("followers_type").await?.to_string();
            if followers_type == "specific" {
                action.set("followers_partner_field_name", Value::Bool(false)).await?;
            } else if followers_type == "generic" {
                action.set("partner_ids", Value::Bool(false)).await?;
                let model = action.recs("model_id").await?.get("model").await?.to_string();
                // `domain = [('model', '=', action.model_id.model), ("relation", "=", "res.partner")]`
                let domain = v!([
                    v!(["model", "=", model.as_str()]),
                    v!(["relation", "=", "res.partner"]),
                ]);
                let ir_model_fields = recs.model("ir.model.fields");
                let named = ir_model_fields
                    .search(
                        &v!([
                            v!(["model", "=", model.as_str()]),
                            v!(["relation", "=", "res.partner"]),
                            v!(["name", "=", "partner_id"]),
                        ]),
                        0,
                        Some(1),
                        None,
                    )
                    .await?;
                let found = if !named.is_empty() {
                    named
                } else {
                    ir_model_fields.search(&domain, 0, Some(1), None).await?
                };
                let name = if found.is_empty() {
                    Value::Bool(false)
                } else {
                    found.get("name").await?
                };
                action.set("followers_partner_field_name", name).await?;
            } else {
                action.set("partner_ids", Value::Bool(false)).await?;
                action.set("followers_partner_field_name", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_has_activity_plans(self)` (ir_actions_server.py:215),
    /// `@api.depends('model_id')`.
    pub(super) async fn _compute_has_activity_plans(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.set("has_activity_plans", Value::Bool(false)).await?;
        for action in recs.iter() {
            let model = action.recs("model_id").await?.get("model").await?.to_string();
            let count = recs
                .model("mail.activity.plan")
                .search_count(
                    &v!([
                        "|",
                        v!(["res_model", "=", false]),
                        v!(["res_model", "=", model.as_str()]),
                    ]),
                    Some(1),
                )
                .await?;
            action.set("has_activity_plans", Value::from(count > 0)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_activity_plan_id(self)` (ir_actions_server.py:223),
    /// `@api.depends('model_id', 'state')`.
    pub(super) async fn _compute_activity_plan_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let to_reset = recs
            .filtered(|action| {
                Box::pin(async move {
                    if action.get("state").await? != v!("next_activity") {
                        return Ok(true);
                    }
                    let plan = action.recs("activity_plan_id").await?;
                    // `act.activity_plan_id.res_model and act.model_id.model != act.activity_plan_id.res_model`
                    let plan_res_model = plan.get("res_model").await?;
                    if !plan_res_model.is_truthy() {
                        return Ok(false);
                    }
                    let model = action.recs("model_id").await?.get("model").await?;
                    Ok(!model.py_eq(&plan_res_model))
                })
            })
            .await?;
        to_reset.set("activity_plan_id", Value::Bool(false)).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_onchange_activity_plan_id(self)` (ir_actions_server.py:228),
    /// `@api.onchange('activity_plan_id')`.
    pub(super) async fn _onchange_activity_plan_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        if !recs.recs("activity_plan_id").await?.is_empty() {
            recs.set("activity_type_id", Value::Bool(false)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_activity_type_id(self)` (ir_actions_server.py:233),
    /// `@api.depends('model_id', 'state')`.
    pub(super) async fn _compute_activity_type_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let to_reset = recs
            .filtered(|action| {
                Box::pin(async move {
                    Ok(action.get("state").await? != v!("next_activity")
                        || !action.recs("activity_plan_id").await?.is_empty())
                })
            })
            .await?;
        to_reset.set("activity_type_id", Value::Bool(false)).await?;
        for action in recs.difference(&to_reset)?.iter() {
            let activity_type_id = action.recs("activity_type_id").await?;
            let model = action.recs("model_id").await?.get("model").await?;
            let type_res_model = activity_type_id.get("res_model").await?;
            if activity_type_id.is_empty() || !model.py_eq(&type_res_model) {
                // Python: `action.activity_type_id = action.env['mail.activity']
                //   ._default_activity_type_for_model(action.model_id.model)`
                let default_type = ret_records_or_false(
                    recs
                        .model("mail.activity")
                        .call("_default_activity_type_for_model", &[model], &Object::new())
                        .await?,
                );
                action.set("activity_type_id", default_type).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_onchange_activity_type_id(self)` (ir_actions_server.py:241),
    /// `@api.onchange('activity_type_id')`.
    pub(super) async fn _onchange_activity_type_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let activity_type_id = recs.recs("activity_type_id").await?;
        if !activity_type_id.is_empty() {
            recs.set("activity_plan_id", Value::Bool(false)).await?;
        }
        // `self.activity_summary = self.activity_type_id.name` — an empty
        // recordset reads as False, like Python
        recs.set("activity_summary", activity_type_id.get("name").await?).await?;
        recs.set("activity_note", activity_type_id.get("default_note").await?).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_activity_date_deadline_range(self)` (ir_actions_server.py:248),
    /// `@api.depends('state')`.
    pub(super) async fn _compute_activity_date_deadline_range(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let to_reset = recs
            .filtered(|action| {
                Box::pin(async move { Ok(action.get("state").await? != v!("next_activity")) })
            })
            .await?;
        to_reset.set("activity_date_deadline_range", Value::Bool(false)).await?;
        let to_default = recs
            .difference(&to_reset)?
            .filtered(|action| {
                Box::pin(async move { Ok(!action.get("activity_date_deadline_range").await?.is_truthy()) })
            })
            .await?;
        to_default.set("activity_date_deadline_range", Value::Int(1)).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_activity_date_deadline_range_type(self)` (ir_actions_server.py:255),
    /// `@api.depends('state')`.
    pub(super) async fn _compute_activity_date_deadline_range_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let to_reset = recs
            .filtered(|action| {
                Box::pin(async move { Ok(action.get("state").await? != v!("next_activity")) })
            })
            .await?;
        to_reset.set("activity_date_deadline_range_type", Value::Bool(false)).await?;
        let to_default = recs
            .difference(&to_reset)?
            .filtered(|action| {
                Box::pin(async move { Ok(!action.get("activity_date_deadline_range_type").await?.is_truthy()) })
            })
            .await?;
        to_default.set("activity_date_deadline_range_type", v!("days")).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_activity_user_type(self)` (ir_actions_server.py:262),
    /// `@api.depends('activity_plan_id')`.
    pub(super) async fn _compute_activity_user_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let to_reset = recs
            .filtered(|action| {
                Box::pin(async move {
                    let plan = action.recs("activity_plan_id").await?;
                    Ok(!plan.is_empty() && !plan.get("has_user_on_demand").await?.is_truthy())
                })
            })
            .await?;
        to_reset.set("activity_user_type", Value::Bool(false)).await?;
        let to_default = recs
            .difference(&to_reset)?
            .filtered(|action| {
                Box::pin(async move { Ok(!action.get("activity_user_type").await?.is_truthy()) })
            })
            .await?;
        to_default.set("activity_user_type", v!("specific")).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_activity_user_id(self)` (ir_actions_server.py:269),
    /// `@api.depends('activity_user_type')`.
    pub(super) async fn _compute_activity_user_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let to_reset = recs
            .filtered(|action| {
                Box::pin(async move { Ok(action.get("activity_user_type").await? != v!("specific")) })
            })
            .await?;
        to_reset.set("activity_user_id", Value::Bool(false)).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_activity_role_id(self)` (ir_actions_server.py:274),
    /// `@api.depends('activity_user_type')`.
    pub(super) async fn _compute_activity_role_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let to_reset = recs
            .filtered(|action| {
                Box::pin(async move { Ok(action.get("activity_user_type").await? != v!("role")) })
            })
            .await?;
        to_reset.set("activity_role_id", Value::Bool(false)).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_activity_user_field_name(self)` (ir_actions_server.py:279),
    /// `@api.depends('model_id', 'activity_user_type')`.
    pub(super) async fn _compute_activity_user_field_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let to_compute = recs
            .filtered(|action| {
                Box::pin(async move { Ok(action.get("activity_user_type").await? == v!("generic")) })
            })
            .await?;
        recs.difference(&to_compute)?
            .set("activity_user_field_name", Value::Bool(false))
            .await?;
        for action in to_compute.iter() {
            let model = action.recs("model_id").await?.get("model").await?.to_string();
            // `domain = [('model', '=', action.model_id.model), ("relation", "=", "res.users")]`
            let domain = v!([
                v!(["model", "=", model.as_str()]),
                v!(["relation", "=", "res.users"]),
            ]);
            let ir_model_fields = recs.model("ir.model.fields");
            let named = ir_model_fields
                .search(
                    &v!([
                        v!(["model", "=", model.as_str()]),
                        v!(["relation", "=", "res.users"]),
                        v!(["name", "=", "user_id"]),
                    ]),
                    0,
                    Some(1),
                    None,
                )
                .await?;
            let found = if !named.is_empty() {
                named
            } else {
                ir_model_fields.search(&domain, 0, Some(1), None).await?
            };
            let name = if found.is_empty() { Value::Bool(false) } else { found.get("name").await? };
            action.set("activity_user_field_name", name).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@api.model def _warning_depends(self)` (ir_actions_server.py:291): the
    /// fields the `warning` compute depends on, on top of the base ones.
    pub(super) async fn _warning_depends(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let Ret::Value(base_depends) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal("ir.actions.server._warning_depends did not return a list"));
        };
        let mut depends = base_depends.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        depends.extend([
            v!("activity_date_deadline_range"),
            v!("model_id"),
            v!("template_id"),
            v!("state"),
            v!("followers_type"),
            v!("followers_partner_field_name"),
            v!("activity_user_type"),
            v!("activity_user_field_name"),
        ]);
        Ok(Ret::Value(Value::from_vec(depends)))
    }
}

odoo_orm::method! {
    /// `_get_warning_messages(self)` (ir_actions_server.py:304): the warnings
    /// to show on the action form, on top of the base ones.
    pub(super) async fn _get_warning_messages(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.ensure_one()?;
        let Ret::Value(base_warnings) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal("ir.actions.server._get_warning_messages did not return a list"));
        };
        let mut warnings = base_warnings.as_slice().map(<[Value]>::to_vec).unwrap_or_default();

        let state = recs.get("state").await?.to_string();
        let model_id = recs.recs("model_id").await?;

        let due_in = recs.get("activity_date_deadline_range").await?.to_i64().unwrap_or(0);
        if due_in < 0 {
            warnings.push(v!("The 'Due In' value can't be negative."));
        }

        let template_id = recs.recs("template_id").await?;
        if state == "mail_post" && !template_id.is_empty() && template_id.recs("model_id").await? != model_id {
            // Python: `_("Mail template model of $(action_name)s does not match action model.",
            //   action_name=self.name)` — the placeholder is spelled `$(...)s`
            // (not `%(...)s`), so the `%`-formatting keeps it literal
            warnings.push(v!("Mail template model of $(action_name)s does not match action model."));
        }

        if matches!(state.as_str(), "mail_post" | "log_note" | "followers" | "remove_followers" | "next_activity")
            && (model_id.get("transient").await?.is_truthy() || model_id.get("abstract").await?.is_truthy())
        {
            warnings.push(v!("This action cannot be done on transient or abstract models."));
        }

        if matches!(state.as_str(), "followers" | "remove_followers" | "log_note")
            && !model_id.get("is_mail_thread").await?.is_truthy()
        {
            warnings.push(v!("This action can only be done on a mail thread models"));
        }

        if state == "next_activity" && !model_id.get("is_mail_activity").await?.is_truthy() {
            warnings.push(v!("A next activity can only be planned on models that use activities."));
        }

        if matches!(state.as_str(), "followers" | "remove_followers")
            && recs.get("followers_type").await? == v!("generic")
            && recs.get("followers_partner_field_name").await?.is_truthy()
        {
            // Python: `fields, field_chain_str, _property = self._get_relation_chain(
            //   "followers_partner_field_name")` — the helper is the private
            // typed `get_relation_chain` of the base port (unit
            // base-ir-actions-server), not callable across crates.
            let _field_chain_str = recs.get("followers_partner_field_name").await?;
            todo!(
                "TODO(port): ir_actions_server.py:326 uses self._get_relation_chain \
                 (private helper of unit base-ir-actions-server)"
            );
        }

        if state == "next_activity"
            && recs.get("activity_user_type").await? == v!("generic")
            && recs.get("activity_user_field_name").await?.is_truthy()
        {
            todo!(
                "TODO(port): ir_actions_server.py:334 uses self._get_relation_chain \
                 (private helper of unit base-ir-actions-server)"
            );
        }

        Ok(Ret::Value(Value::from_vec(warnings)))
    }
}

odoo_orm::method! {
    /// `_run_action_followers_multi(self, eval_context=None)` (ir_actions_server.py:343):
    /// subscribe the partners to the target records.
    pub(super) async fn _run_action_followers_multi(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _eval_context: Option<Value> = p.opt("eval_context")?;
        p.done()?;
        let model_name = recs.get("model_name").await?.to_string();
        let model = recs.env().model(&model_name);
        // Python: `if hasattr(Model, 'message_subscribe'):`
        if model.class().method_chain("message_subscribe").is_some() {
            let records = active_ids_records(recs, &model_name)?;
            let partner_ids = if recs.get("followers_type").await? == v!("specific") {
                recs.recs("partner_ids").await?
            } else {
                let followers_field = recs.get("followers_partner_field_name").await?.to_string();
                records.mapped_recs(&followers_field).await?
            };
            let mut kwargs_message_subscribe = vals! {
                "partner_ids": Value::from_vec(partner_ids.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>()),
            };
            let subtype_ids = recs.recs("subtype_ids").await?;
            if !subtype_ids.is_empty() {
                kwargs_message_subscribe.insert(
                    "subtype_ids".to_string(),
                    Value::from_vec(subtype_ids.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>()),
                );
            }
            records.call("message_subscribe", &[], &kwargs_message_subscribe).await?;
        }
        Ok(Ret::Value(Value::Bool(false)))
    }
}

odoo_orm::method! {
    /// `_run_action_remove_followers_multi(self, eval_context=None)` (ir_actions_server.py:358):
    /// unsubscribe the partners from the target records.
    pub(super) async fn _run_action_remove_followers_multi(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _eval_context: Option<Value> = p.opt("eval_context")?;
        p.done()?;
        let model_name = recs.get("model_name").await?.to_string();
        let model = recs.env().model(&model_name);
        // Python: `if hasattr(Model, 'message_unsubscribe'):`
        if model.class().method_chain("message_unsubscribe").is_some() {
            let records = active_ids_records(recs, &model_name)?;
            let partner_ids = if recs.get("followers_type").await? == v!("specific") {
                recs.recs("partner_ids").await?
            } else {
                let followers_field = recs.get("followers_partner_field_name").await?.to_string();
                records.mapped_recs(&followers_field).await?
            };
            records
                .call(
                    "message_unsubscribe",
                    &[],
                    &vals! {
                        "partner_ids": Value::from_vec(partner_ids.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>()),
                    },
                )
                .await?;
        }
        Ok(Ret::Value(Value::Bool(false)))
    }
}

odoo_orm::method! {
    /// `_is_recompute(self)` (ir_actions_server.py:370): when an activity is
    /// set on update of a record, update might be triggered many times by
    /// recomputes. When need to know it to skip these steps. Except if the
    /// computed field is supposed to trigger the action.
    pub(super) async fn _is_recompute(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let model_name = recs.get("model_name").await?.to_string();
        let records = active_ids_records(recs, &model_name)?;
        let old_values = recs.env().context().get("old_values").cloned().unwrap_or(Value::Null);
        if old_values.is_truthy() {
            let domain_post = recs.env().context().get("domain_post").cloned().unwrap_or(Value::Null);
            let mut tracked_fields: Vec<String> = Vec::new();
            if domain_post.is_truthy() {
                for leaf in domain_post.as_slice().unwrap_or_default() {
                    // Python: `if isinstance(leaf, (tuple, list)): tracked_fields.append(leaf[0])`
                    if let Some(first) = leaf.idx(0) {
                        tracked_fields.push(first.to_string());
                    }
                }
            }
            // `fields_to_check = [field for record, field_names in old_values.items()
            //    for field in field_names if field not in tracked_fields]` —
            // `old_values` is `{record.id: {field_name: old_value}}` (the
            // base_automation shape), so iterating `field_names` yields the
            // field names
            let mut fields_to_check: Vec<String> = Vec::new();
            for (_record, field_names) in old_values.as_object().unwrap_or(&Object::new()) {
                if let Some(names) = field_names.as_object() {
                    for name in names.keys() {
                        if !tracked_fields.contains(name) {
                            fields_to_check.push(name.clone());
                        }
                    }
                }
            }
            if let Some(first) = fields_to_check.first() {
                let field = records.class().get_field(first)?;
                // Pick an arbitrary field; if it is marked to be recomputed,
                // it means we are in an extraneous write triggered by the recompute.
                // In this case, we should not create a new activity.
                let to_compute = recs
                    .env()
                    .records_to_compute(&(field.model_name.clone(), field.name.clone()))?;
                if !records.intersect(&to_compute)?.is_empty() {
                    return Ok(Ret::Value(Value::Bool(true)));
                }
            }
        }
        Ok(Ret::Value(Value::Bool(false)))
    }
}

odoo_orm::method! {
    /// `_run_action_log_note_multi(self, eval_context=None)` (ir_actions_server.py:396):
    /// log the internal note on the target records.
    pub(super) async fn _run_action_log_note_multi(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _eval_context: Option<Value> = p.opt("eval_context")?;
        p.done()?;
        let context = recs.env().context();
        if !context.get("active_ids").map(Value::is_truthy).unwrap_or(false)
            && !context.get("active_id").map(Value::is_truthy).unwrap_or(false)
        {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        if call_value(recs, "_is_recompute", &[], &Object::new()).await?.is_truthy() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let res_ids = context
            .get("active_ids")
            .cloned()
            .unwrap_or_else(|| Value::from_vec(vec![context.get("active_id").cloned().unwrap_or(Value::Null)]));

        // Clean context from default_type to avoid making attachment
        // with wrong values in subsequent operations
        let mut cleaned_ctx = context.clone();
        cleaned_ctx.shift_remove("default_type");
        cleaned_ctx.shift_remove("default_parent_id");

        let model_name = recs.get("model_name").await?.to_string();
        let records = recs
            .env()
            .model(&model_name)
            .with_context(ContextReplace(cleaned_ctx))
            .browse(ids_of_value(&res_ids));
        // Python: `bodies = {rec.id: self.log_note_note for rec in records}` —
        // a dict keyed by the record ids; the port carries the pairs (the
        // integrator aligns mail.thread._message_log_batch, see the status file)
        let mut bodies: Vec<Value> = Vec::with_capacity(records.len());
        for record in records.iter() {
            bodies.push(Value::from_vec(vec![
                record.id().ok().map(|id| id.to_value()).unwrap_or(Value::Bool(false)),
                recs.get("log_note_note").await?,
            ]));
        }
        records
            .call("_message_log_batch", &[Value::from_vec(bodies)], &vals! {"message_type": "notification"})
            .await?;
        Ok(Ret::Value(Value::Bool(false)))
    }
}

odoo_orm::method! {
    /// `_run_action_mail_post_multi(self, eval_context=None)` (ir_actions_server.py:412):
    /// post the mail template on the target records, or send it in batch when
    /// the model is not a mail thread.
    pub(super) async fn _run_action_mail_post_multi(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _eval_context: Option<Value> = p.opt("eval_context")?;
        p.done()?;
        let template_id = recs.recs("template_id").await?;
        let context = recs.env().context();
        if template_id.is_empty()
            || (!context.get("active_ids").map(Value::is_truthy).unwrap_or(false)
                && !context.get("active_id").map(Value::is_truthy).unwrap_or(false))
            || call_value(recs, "_is_recompute", &[], &Object::new()).await?.is_truthy()
        {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let res_ids = context
            .get("active_ids")
            .cloned()
            .unwrap_or_else(|| Value::from_vec(vec![context.get("active_id").cloned().unwrap_or(Value::Null)]));
        let model_id = recs.recs("model_id").await?;
        if res_ids.is_truthy() && model_id != template_id.recs("model_id").await? {
            return Err(OdooError::internal(
                recs
                    .env()
                    .translate("The model of the mail template is different from the one on the action server")
                    .await?
                    .as_str(),
            ));
        }

        // Clean context from default_type to avoid making attachment
        // with wrong values in subsequent operations
        let mut cleaned_ctx = context.clone();
        cleaned_ctx.shift_remove("default_type");
        cleaned_ctx.shift_remove("default_parent_id");
        cleaned_ctx.insert("mail_post_autofollow_author_skip".to_string(), v!(true)); // do not subscribe random people to records
        cleaned_ctx.insert("mail_post_autofollow".to_string(), recs.get("mail_post_autofollow").await?);
        let model_name = recs.get("model_name").await?.to_string();
        if registry_is_descendant(recs.env().registry(), &model_name, "mail.thread")? {
            let records = recs
                .env()
                .model(&model_name)
                .with_context(ContextReplace(cleaned_ctx))
                .browse(ids_of_value(&res_ids));
            let subtype_id = call_value(
                &recs.model("ir.model.data"),
                "_xmlid_to_res_id",
                &[v!("mail.mt_comment")],
                &Object::new(),
            )
            .await?;
            // Python: `records.message_post_with_source(self.template_id,
            //   message_type='auto_comment', subtype_id=subtype_id)` — the
            // template recordset travels as its ids (contract §13)
            records
                .call(
                    "message_post_with_source",
                    &[rec_ids_value(&template_id)?],
                    &vals! {"message_type": "auto_comment", "subtype_id": subtype_id},
                )
                .await?;
        } else {
            let template = template_id.with_context(ContextReplace(cleaned_ctx));
            template
                .call(
                    "send_mail_batch",
                    &[res_ids],
                    &vals! {"force_send": false, "raise_exception": false},
                )
                .await?;
        }
        Ok(Ret::Value(Value::Bool(false)))
    }
}

odoo_orm::method! {
    /// `_run_action_next_activity_multi(self, eval_context=None)` (ir_actions_server.py:439):
    /// schedule the planned or typed activity on the target records.
    pub(super) async fn _run_action_next_activity_multi(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _eval_context: Option<Value> = p.opt("eval_context")?;
        p.done()?;
        let range_type = match recs.get("activity_date_deadline_range_type").await? {
            kind if kind.is_truthy() => kind.to_string(),
            _ => "days".to_string(),
        };
        let range = recs.get("activity_date_deadline_range").await?.to_i64().unwrap_or(0);
        // `relativedelta(**{self.activity_date_deadline_range_type or 'days': self.activity_date_deadline_range})`
        let delta = match range_type.as_str() {
            "weeks" => RelativeDelta::weeks(range),
            "months" => RelativeDelta::months(range),
            _ => RelativeDelta::days(range),
        };
        // Python: `fields.Date.context_today(self) + relativedelta(**{...})` —
        // the deltas here are date-only, so the sum is a date
        let base_date = (date_context_today(recs, None).await? + delta)
            .as_date()
            .ok_or_else(|| OdooError::internal("the activity deadline delta must be date-only"))?;

        let activity_plan_id = recs.recs("activity_plan_id").await?;
        let activity_type_id = recs.recs("activity_type_id").await?;
        let schedule = recs.model("mail.activity.schedule");
        if !activity_plan_id.is_empty() {
            let created = schedule
                .create(vec![vals! {
                    "plan_date": Value::Date(base_date),
                    "plan_id": id_or_false(&activity_plan_id)?,
                    "plan_on_demand_user_id": id_or_false(&recs.recs("activity_user_id").await?)?,
                    "plan_on_demand_role_id": id_or_false(&recs.recs("activity_role_id").await?)?,
                    "activity_user_id_fname": recs.get("activity_user_field_name").await?,
                }])
                .await?;
            created.call("action_schedule_plan", &[], &Object::new()).await?;
        } else if !activity_type_id.is_empty() {
            let created = schedule
                .create(vec![vals! {
                    "activity_type_id": id_or_false(&activity_type_id)?,
                    "activity_user_id": id_or_false(&recs.recs("activity_user_id").await?)?,
                    "activity_role_id": id_or_false(&recs.recs("activity_role_id").await?)?,
                    "date_deadline": Value::Date(base_date),
                    "note": recs.get("activity_note").await?,
                    "summary": recs.get("activity_summary").await?,
                    "activity_user_id_fname": recs.get("activity_user_field_name").await?,
                }])
                .await?;
            created.call("action_schedule_activities", &[], &Object::new()).await?;
        }
        Ok(Ret::Value(Value::Bool(false)))
    }
}

odoo_orm::method! {
    /// `@api.model def _get_eval_context(self, action=None)` (ir_actions_server.py:464):
    /// override the method giving the evaluation context but also the context
    /// used in all subsequent calls. Add the `mail_notify_force_send` key set
    /// to False in the context, so all notification emails linked to the
    /// currently executed action are set in the queue instead of sent
    /// directly, avoiding possible break in transactions.
    pub(super) async fn _get_eval_context(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // Python: `super(IrActionsServer, self.with_context(mail_notify_force_send=False))`
        cx.call_super(&recs.with_context(vals! {"mail_notify_force_send": false}), args, kwargs).await
    }
}

odoo_orm::method! {
    /// `_default_subtype_ids(self)` (ir_actions_server.py:63): the
    /// `default=lambda self: self.env.ref('mail.mt_comment').ids` of
    /// `subtype_ids`.
    pub(super) async fn _default_subtype_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let comment = recs.env().ref_("mail.mt_comment", true).await?;
        let ids = match comment {
            Some(comment) if !comment.is_empty() => {
                Value::from_vec(comment.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>())
            }
            _ => Value::from_vec(Vec::<Value>::new()),
        };
        Ok(Ret::Value(ids))
    }
}

/// `Model.browse(self.env.context.get('active_ids', self.env.context.get('active_id')))`:
/// the target records of a runner, from the context.
fn active_ids_records(recs: &Records, model_name: &str) -> OdooResult<Records> {
    let context = recs.env().context();
    let ids_value = context
        .get("active_ids")
        .cloned()
        .unwrap_or_else(|| context.get("active_id").cloned().unwrap_or(Value::Null));
    Ok(recs.env().model(model_name).browse(ids_of_value(&ids_value)))
}

/// The `id` a runner method returning a recordset carries (`False` when
/// empty, like a falsy Python recordset).
fn ret_records_or_false(ret: Ret) -> Value {
    match ret {
        Ret::Records(records) => rec_ids_value(&records).unwrap_or(Value::Bool(false)),
        _ => Value::Bool(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_describes_the_redefinition() {
        let meta = IrActionsServer.meta();
        assert_eq!(meta.name.as_deref(), Some("ir.actions.server"));
        assert_eq!(meta.description.as_deref(), Some("Server Action"));
        assert_eq!(
            meta.inherit,
            vec![
                "ir.actions.server".to_string(),
                "mail.thread".to_string(),
                "mail.activity.mixin".to_string(),
            ]
        );
    }

    #[test]
    fn test_fields_match_the_python_declarations() {
        let fields = IrActionsServer.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name", "model_id", "crud_model_id", "link_field_id", "update_path", "value",
                "evaluation_type", "webhook_url", "state", "followers_type",
                "followers_partner_field_name", "partner_ids", "subtype_ids", "template_id",
                "mail_post_autofollow", "log_note_note", "has_activity_plans", "activity_plan_id",
                "activity_plan_has_user_on_demand", "activity_type_id", "activity_summary",
                "activity_note", "activity_date_deadline_range", "activity_date_deadline_range_type",
                "activity_user_type", "activity_user_id", "activity_user_field_name", "activity_role_id",
            ]
        );
        let field_of = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // the tracking redeclarations
        for name in ["name", "model_id", "crud_model_id", "link_field_id", "update_path", "value", "evaluation_type", "webhook_url"] {
            assert!(field_of(name).has_tracking(), "{name} is tracking=True");
        }
        // the state redeclaration: tracking + selection_add + ondelete
        let state = field_of("state");
        assert!(state.has_tracking());
        match &state.args {
            FieldArgs::Selection { selection, selection_add, ondelete, .. } => {
                assert!(selection.is_none(), "the inherited selection is kept by the merge");
                assert_eq!(
                    selection_add.as_ref().unwrap().iter().map(|(value, _)| value.as_str()).collect::<Vec<_>>(),
                    vec!["next_activity", "mail_post", "log_note", "followers", "remove_followers", "code"],
                );
                assert_eq!(ondelete.as_ref().unwrap().len(), 5);
            }
            _ => panic!("state is a selection"),
        }
        // the compute/store/readonly shape of the followers fields
        let compute_name = |field: &odoo_orm::fields::FieldDef| field.compute.as_ref().and_then(MethodSpec::as_name);
        let followers_type = field_of("followers_type");
        assert_eq!(compute_name(followers_type), Some("_compute_followers_type"));
        assert_eq!(followers_type.store, Some(true));
        assert_eq!(followers_type.readonly, Some(false));
        // template_id: domain, ondelete set null
        let template_id = field_of("template_id");
        assert_eq!(template_id.comodel(), Some("mail.template"));
        assert_eq!(compute_name(template_id), Some("_compute_template_id"));
        // activity_plan_has_user_on_demand: related
        assert_eq!(
            field_of("activity_plan_has_user_on_demand").related.as_deref(),
            Some("activity_plan_id.has_user_on_demand")
        );
        // subtype_ids default
        assert_eq!(
            field_of("subtype_ids")
                .default
                .as_ref()
                .and_then(MethodSpec::as_name),
            Some("_default_subtype_ids"),
            "default=lambda self: self.env.ref('mail.mt_comment').ids"
        );
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = IrActionsServer.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_name_depends",
                "_generate_action_name",
                "_check_activity_plan_and_type",
                "_compute_available_model_ids",
                "_compute_template_id",
                "_compute_mail_post_autofollow",
                "_compute_log_note_note",
                "_compute_followers_type",
                "_compute_followers_info",
                "_compute_has_activity_plans",
                "_compute_activity_plan_id",
                "_onchange_activity_plan_id",
                "_compute_activity_type_id",
                "_onchange_activity_type_id",
                "_compute_activity_date_deadline_range",
                "_compute_activity_date_deadline_range_type",
                "_compute_activity_user_type",
                "_compute_activity_user_id",
                "_compute_activity_role_id",
                "_compute_activity_user_field_name",
                "_warning_depends",
                "_get_warning_messages",
                "_run_action_followers_multi",
                "_run_action_remove_followers_multi",
                "_is_recompute",
                "_run_action_log_note_multi",
                "_run_action_mail_post_multi",
                "_run_action_next_activity_multi",
                "_get_eval_context",
                "_default_subtype_ids",
            ]
        );
        let flags_of = |name: &str| methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap();
        assert_eq!(
            flags_of("_check_activity_plan_and_type").constrains,
            vec!["activity_plan_id", "activity_type_id"]
        );
        assert_eq!(flags_of("_compute_available_model_ids").depends, vec!["state"]);
        assert_eq!(flags_of("_compute_followers_info").depends, vec!["followers_type"]);
        assert_eq!(flags_of("_onchange_activity_plan_id").onchange, vec!["activity_plan_id"]);
        assert!(flags_of("_warning_depends").model);
        assert!(flags_of("_get_eval_context").model);
        assert!(flags_of("_default_subtype_ids").model);
    }
}
