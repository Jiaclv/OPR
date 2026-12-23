//! Port of `odoo/addons/mail/wizard/mail_activity_schedule.py` (unit
//! mail-wiz-base_module_uninstall), part 1: the `MailActivitySchedule`
//! (`mail.activity.schedule`) model description, `default_get`, the plan- and
//! activity-based scheduling API and the tools. The compute / onchange /
//! constraint methods live in the sibling module
//! `mail_activity_schedule_computes`.
//!
//! The local helper [`parse_res_ids`] ports `parse_res_ids` of
//! `odoo/addons/mail/tools/parser.py` (the file is not covered by any porting
//! unit — see porting/plans/mail-models.json; the port mirrors the Python
//! text).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::environments::Environment;
use odoo_orm::fields::{DomainSpec, FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;

/// `_batch_size = 500` (mail_activity_schedule.py:18): the biggest number of
/// records the wizard schedules on in one shot.
pub(crate) const _BATCH_SIZE: i64 = 500;

/// `class MailActivitySchedule(models.TransientModel)`
/// (mail_activity_schedule.py:15): `_name = 'mail.activity.schedule'`,
/// `_description = 'Activity schedule plan Wizard'`, `_batch_size = 500`.
pub struct MailActivitySchedule;

impl ModelDef for MailActivitySchedule {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.activity.schedule")
            .description("Activity schedule plan Wizard")
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // res_model_id = fields.Many2one('ir.model', string="Applies to",
            //     compute="_compute_res_model_id", compute_sudo=True,
            //     ondelete="cascade", precompute=True, readonly=False, required=False, store=True)
            FieldDef::many2one("res_model_id", "ir.model")
                .string("Applies to")
                .compute("_compute_res_model_id")
                .compute_sudo(true)
                .ondelete("cascade")
                .precompute(true)
                .readonly(false)
                .required(false)
                .store(true),
            // res_model = fields.Char("Model", readonly=False, required=False)
            FieldDef::char("res_model").string("Model").readonly(false).required(false),
            // res_ids = fields.Text('Document IDs', compute='_compute_res_ids',
            //     readonly=False, store=True, precompute=True)
            FieldDef::text("res_ids")
                .string("Document IDs")
                .compute("_compute_res_ids")
                .readonly(false)
                .store(true)
                .precompute(true),
            // is_batch_mode = fields.Boolean('Use in batch', compute='_compute_is_batch_mode')
            FieldDef::boolean("is_batch_mode").string("Use in batch").compute("_compute_is_batch_mode"),
            // company_id = fields.Many2one('res.company', 'Company',
            //     compute='_compute_company_id', required=False)
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .compute("_compute_company_id")
                .required(false),
            // usage
            // error = fields.Html(compute='_compute_error')
            FieldDef::html("error").compute("_compute_error"),
            // has_error = fields.Boolean(compute='_compute_error')
            FieldDef::boolean("has_error").compute("_compute_error"),
            // warning = fields.Html(compute='_compute_error')
            FieldDef::html("warning").compute("_compute_error"),
            // has_warning = fields.Boolean(compute='_compute_error')
            FieldDef::boolean("has_warning").compute("_compute_error"),
            // plan-based
            // plan_available_ids = fields.Many2many('mail.activity.plan',
            //     compute='_compute_plan_available_ids', store=True, compute_sudo=True)
            FieldDef::many2many("plan_available_ids", "mail.activity.plan", "", "", "")
                .compute("_compute_plan_available_ids")
                .store(true)
                .compute_sudo(true),
            // plan_id = fields.Many2one('mail.activity.plan', domain="[('id', 'in', plan_available_ids)]",
            //     compute='_compute_plan_id', store=True, readonly=False)
            FieldDef::many2one("plan_id", "mail.activity.plan")
                .domain(DomainSpec::Expr("[('id', 'in', plan_available_ids)]".to_string()))
                .compute("_compute_plan_id")
                .store(true)
                .readonly(false),
            // plan_has_user_on_demand = fields.Boolean(related="plan_id.has_user_on_demand")
            FieldDef::boolean("plan_has_user_on_demand").related("plan_id.has_user_on_demand"),
            // plan_schedule_line_ids = fields.One2many('mail.activity.schedule.line',
            //     'activity_schedule_id', string='Schedule Lines',
            //     compute='_compute_plan_schedule_line_ids')
            FieldDef::one2many("plan_schedule_line_ids", "mail.activity.schedule.line", "activity_schedule_id")
                .string("Schedule Lines")
                .compute("_compute_plan_schedule_line_ids"),
            // plan_on_demand_user_id = fields.Many2one('res.users', 'Assigned To',
            //     help='Choose assignation for activities with on demand assignation.',
            //     default=lambda self: self.env.user)
            FieldDef::many2one("plan_on_demand_user_id", "res.users")
                .string("Assigned To")
                .help("Choose assignation for activities with on demand assignation.")
                .default("_default_plan_on_demand_user_id"),
            // plan_on_demand_role_id = fields.Many2one('res.role', 'Assigned Role',
            //     help='Choose assignation for activities with on demand assignation.')
            FieldDef::many2one("plan_on_demand_role_id", "res.role")
                .string("Assigned Role")
                .help("Choose assignation for activities with on demand assignation."),
            // plan_date = fields.Date('Plan Date', compute='_compute_plan_date',
            //     store=True, readonly=False)
            FieldDef::date("plan_date")
                .string("Plan Date")
                .compute("_compute_plan_date")
                .store(true)
                .readonly(false),
            // activity-based
            // activity_type_available_ids = fields.Many2many('mail.activity.type',
            //     compute='_compute_activity_type_available_ids', compute_sudo=True)
            FieldDef::many2many("activity_type_available_ids", "mail.activity.type", "", "", "")
                .compute("_compute_activity_type_available_ids")
                .compute_sudo(true),
            // activity_type_id = fields.Many2one('mail.activity.type', string='Activity Type',
            //     compute='_compute_activity_type_id', store=True, readonly=False,
            //     domain="['|', ('res_model', '=', False), ('res_model', '=', res_model)]",
            //     ondelete='set null')
            FieldDef::many2one("activity_type_id", "mail.activity.type")
                .string("Activity Type")
                .compute("_compute_activity_type_id")
                .store(true)
                .readonly(false)
                .domain(DomainSpec::Expr(
                    "['|', ('res_model', '=', False), ('res_model', '=', res_model)]".to_string(),
                ))
                .ondelete("set null"),
            // activity_category = fields.Selection(related='activity_type_id.category', readonly=True)
            FieldDef::selection("activity_category", SelectionSpec::Static(Vec::new()))
                .related("activity_type_id.category")
                .readonly(true),
            // date_deadline = fields.Date('Due Date', compute="_compute_date_deadline",
            //     readonly=False, store=True)
            FieldDef::date("date_deadline")
                .string("Due Date")
                .compute("_compute_date_deadline")
                .readonly(false)
                .store(true),
            // summary = fields.Char('Summary', compute="_compute_summary", readonly=False, store=True)
            FieldDef::char("summary").string("Summary").compute("_compute_summary").readonly(false).store(true),
            // phone = fields.Char('Phone', compute="_compute_phone", readonly=False, store=True,
            //     compute_sudo=False)
            FieldDef::char("phone")
                .string("Phone")
                .compute("_compute_phone")
                .readonly(false)
                .store(true)
                .compute_sudo(false),
            // note = fields.Html('Note', compute="_compute_note", readonly=False, store=True,
            //     sanitize_style=True)
            FieldDef::html("note")
                .string("Note")
                .html_option("sanitize_style", true)
                .compute("_compute_note")
                .readonly(false)
                .store(true),
            // activity_user_id = fields.Many2one('res.users', 'Assigned to',
            //     compute='_compute_activity_user_id', readonly=False, store=True,
            //     domain=lambda self: [('share', '=', False), ('role', '!=', 'light_user')])
            // (the lambda ignores self: a static domain)
            FieldDef::many2one("activity_user_id", "res.users")
                .string("Assigned to")
                .compute("_compute_activity_user_id")
                .readonly(false)
                .store(true)
                .domain(DomainSpec::Static(v!([v!(["share", "=", false]), v!(["role", "!=", "light_user"])]))),
            // activity_role_id = fields.Many2one('res.role', 'Role',
            //     compute='_compute_activity_role_id', readonly=False, store=True)
            FieldDef::many2one("activity_role_id", "res.role")
                .string("Role")
                .compute("_compute_activity_role_id")
                .readonly(false)
                .store(true),
            // used in both (plan- and activity- based)
            // activity_user_id_fname = fields.Char('User Field',
            //     help="Field name of the user to choose on the record")
            FieldDef::char("activity_user_id_fname")
                .string("User Field")
                .help("Field name of the user to choose on the record"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        use super::mail_activity_schedule_computes;
        vec![
            // @api.model
            Method::new("default_get", default_get).model(),
            Method::new("_default_plan_on_demand_user_id", _default_plan_on_demand_user_id),
            // @api.depends('res_model')
            Method::new("_compute_res_model_id", mail_activity_schedule_computes::_compute_res_model_id)
                .depends(&["res_model"]),
            // @api.depends_context('active_ids')
            Method::new("_compute_res_ids", mail_activity_schedule_computes::_compute_res_ids)
                .depends_context(&["active_ids"]),
            // @api.depends('res_model_id', 'res_ids')
            Method::new("_compute_company_id", mail_activity_schedule_computes::_compute_company_id)
                .depends(&["res_model_id", "res_ids"]),
            // @api.depends('company_id', 'res_model_id', 'res_ids',
            //              'plan_id', 'plan_on_demand_user_id', 'plan_on_demand_role_id',
            //              'plan_available_ids', 'activity_type_id', 'activity_user_id')
            Method::new("_compute_error", mail_activity_schedule_computes::_compute_error).depends(&[
                "company_id",
                "res_model_id",
                "res_ids",
                "plan_id",
                "plan_on_demand_user_id",
                "plan_on_demand_role_id",
                "plan_available_ids",
                "activity_type_id",
                "activity_user_id",
            ]),
            // @api.depends('res_ids')
            Method::new("_compute_is_batch_mode", mail_activity_schedule_computes::_compute_is_batch_mode)
                .depends(&["res_ids"]),
            // @api.depends('company_id', 'res_model')
            Method::new(
                "_compute_plan_available_ids",
                mail_activity_schedule_computes::_compute_plan_available_ids,
            )
            .depends(&["company_id", "res_model"]),
            // @api.depends_context('plan_mode') + @api.depends('plan_available_ids')
            Method::new("_compute_plan_id", mail_activity_schedule_computes::_compute_plan_id)
                .depends_context(&["plan_mode"])
                .depends(&["plan_available_ids"]),
            // @api.onchange('plan_id')
            Method::new("_onchange_plan_id", mail_activity_schedule_computes::_onchange_plan_id)
                .onchange(&["plan_id"]),
            // @api.depends('res_model', 'res_ids')
            Method::new("_compute_plan_date", mail_activity_schedule_computes::_compute_plan_date)
                .depends(&["res_model", "res_ids"]),
            // @api.depends('plan_date', 'plan_id', 'plan_on_demand_user_id', 'plan_on_demand_role_id',
            //              'res_model', 'res_ids')
            Method::new(
                "_compute_plan_schedule_line_ids",
                mail_activity_schedule_computes::_compute_plan_schedule_line_ids,
            )
            .depends(&[
                "plan_date",
                "plan_id",
                "plan_on_demand_user_id",
                "plan_on_demand_role_id",
                "res_model",
                "res_ids",
            ]),
            // @api.depends("res_model")
            Method::new(
                "_compute_activity_type_available_ids",
                mail_activity_schedule_computes::_compute_activity_type_available_ids,
            )
            .depends(&["res_model"]),
            // @api.depends('res_model')
            Method::new("_compute_activity_type_id", mail_activity_schedule_computes::_compute_activity_type_id)
                .depends(&["res_model"]),
            // @api.onchange('activity_type_id')
            Method::new("_onchange_activity_type_id", mail_activity_schedule_computes::_onchange_activity_type_id)
                .onchange(&["activity_type_id"]),
            // @api.depends('activity_type_id')
            Method::new("_compute_date_deadline", mail_activity_schedule_computes::_compute_date_deadline)
                .depends(&["activity_type_id"]),
            // @api.depends('activity_type_id')
            Method::new("_compute_summary", mail_activity_schedule_computes::_compute_summary)
                .depends(&["activity_type_id"]),
            // @api.depends('activity_type_id', 'res_model', 'res_ids')
            Method::new("_compute_phone", mail_activity_schedule_computes::_compute_phone)
                .depends(&["activity_type_id", "res_model", "res_ids"]),
            // @api.depends('activity_type_id')
            Method::new("_compute_note", mail_activity_schedule_computes::_compute_note)
                .depends(&["activity_type_id"]),
            // @api.depends('activity_type_id')
            Method::new("_compute_activity_user_id", mail_activity_schedule_computes::_compute_activity_user_id)
                .depends(&["activity_type_id"]),
            // @api.depends('activity_type_id')
            Method::new("_compute_activity_role_id", mail_activity_schedule_computes::_compute_activity_role_id)
                .depends(&["activity_type_id"]),
            // @api.constrains('res_model_id', 'res_ids', 'plan_id', 'plan_on_demand_user_id',
            //                 'activity_type_id', 'activity_user_id')
            Method::new("_check_consistency", mail_activity_schedule_computes::_check_consistency).constrains(&[
                "res_model_id",
                "res_ids",
                "plan_id",
                "plan_on_demand_user_id",
                "activity_type_id",
                "activity_user_id",
            ]),
            // @api.constrains('res_ids')
            Method::new("_check_res_ids", mail_activity_schedule_computes::_check_res_ids).constrains(&["res_ids"]),
            // @api.readonly + @api.model
            Method::new("get_model_options", get_model_options).model().readonly(),
            // ------------------------------------------------------------
            // PLAN-BASED SCHEDULING API
            // ------------------------------------------------------------
            Method::new("action_schedule_plan", action_schedule_plan),
            Method::new("_check_plan_templates_error", _check_plan_templates_error),
            Method::new("_check_plan_templates_warning", _check_plan_templates_warning),
            // ------------------------------------------------------------
            // ACTIVITY-BASED SCHEDULING API
            // ------------------------------------------------------------
            Method::new("action_schedule_activities", action_schedule_activities),
            Method::new("action_schedule_activities_done", action_schedule_activities_done),
            Method::new("_action_schedule_activities", _action_schedule_activities),
            Method::new("_action_schedule_activities_personal", _action_schedule_activities_personal),
            // ------------------------------------------------------------
            // TOOLS
            // ------------------------------------------------------------
            Method::new("_get_phone_number", _get_phone_number),
            Method::new("_get_phone_number_for_activity", _get_phone_number_for_activity),
            Method::new("_evaluate_res_ids", _evaluate_res_ids),
            Method::new("_get_applied_on_records", _get_applied_on_records),
            Method::new("_get_plan_available_base_domain", _get_plan_available_base_domain),
            Method::new("_plan_filter_activity_templates_to_schedule", _plan_filter_activity_templates_to_schedule),
            Method::new("_get_activity_type_available_base_domain", _get_activity_type_available_base_domain),
            // @api.onchange('activity_user_id', 'activity_type_id')
            Method::new("_onchange_activity_user_id", _onchange_activity_user_id)
                .onchange(&["activity_user_id", "activity_type_id"]),
        ]
    }
}

// ---------------------------------------------------------------------------
// `parse_res_ids` (mail/tools/parser.py:10) — the file is not covered by any
// porting unit; the helper is ported locally for the call sites of this file.
// ---------------------------------------------------------------------------

/// `parse_res_ids(res_ids, env)`: returns the already valid list/tuple of int
/// or returns the literal eval of the string as a list/tuple of int. Void
/// strings / missing values are evaluated as an empty list.
///
/// :param res_ids: a list of ids, tuple or list (the `Value` a context key or
///   a `res_ids` field carries);
///
/// :raise: ValidationError if the provided res_ids is an incorrect type or
///   invalid format;
///
/// :return: list of ids (an empty one where Python returns the falsy value as
///   is — the callers only test its truthiness and length).
pub(crate) fn parse_res_ids(res_ids: &Value, env: &Environment) -> OdooResult<Vec<i64>> {
    let _ = env; // the error message goes through `env._` in Python; the port keeps the English text
    use odoo_tools::cloc::{py_literal_eval, PyLiteral};
    // `if is_list_of(res_ids, int) or not res_ids: return res_ids` — Python
    // returns the value as is (falsy or already a list of int); the port reads
    // it as the ids it carries (an empty list when falsy). Python `bool` is an
    // `int` subclass, so the booleans of a list pass the check like the ints
    let is_int = |v: &Value| matches!(v, Value::Int(_) | Value::Bool(_));
    if odoo_tools::misc::is_list_of(res_ids, is_int) || !res_ids.is_truthy() {
        return Ok(res_ids
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(Value::to_i64)
            .collect());
    }
    let error_msg = format!(
        "Invalid res_ids {} (type {})",
        res_ids,
        res_ids.type_name(),
    );
    // res_ids = ast.literal_eval(res_ids) — on any exception the Python
    // re-raises the ValidationError of the error message
    let literal = py_literal_eval(res_ids.as_str().ok_or_else(|| OdooError::validation(error_msg.clone()))?)
        .map_err(|_| OdooError::validation(error_msg.clone()))?;
    // `if not is_list_of(res_ids, int): raise ValidationError(error_msg)`
    let ids = match &literal {
        PyLiteral::List(items) | PyLiteral::Tuple(items) => items
            .iter()
            .map(|item| match item {
                PyLiteral::Int(id) => Ok(*id),
                // Python `bool` is an `int` subclass, so `is_list_of` accepts
                // the booleans of the literal
                PyLiteral::Bool(b) => Ok(*b as i64),
                _ => Err(OdooError::validation(error_msg.clone())),
            })
            .collect::<OdooResult<Vec<i64>>>()?,
        _ => return Err(OdooError::validation(error_msg)),
    };
    Ok(ids)
}

/// The record ids a context list or `res_ids` field is formatted from, as the
/// `Value` the `res_ids` Text field carries (`f"{context['active_ids']}"` /
/// `f"{[context['active_id']]}"`): the Python list repr.
pub(crate) fn res_ids_repr(items: Vec<Value>) -> Value {
    Value::from_vec(items)
}

// ---------------------------------------------------------------------------
// The model methods of this file (default_get and the scheduling API).
// ---------------------------------------------------------------------------

method! {
    /// `default_get(self, fields)` (mail_activity_schedule.py:21), `@api.model`:
    /// pre-fill the wizard from the active record(s) of the context.
    pub async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_names: Vec<String> = p.get("fields", Vec::new())?;
        p.done()?;
        // res = super().default_get(fields)
        let ret = cx.call_super(recs, args, kwargs).await?;
        let mut res = match ret {
            Ret::Value(value) => value.as_object().cloned().unwrap_or_default(),
            Ret::None => Object::new(),
            Ret::Records(_) => {
                return Err(OdooError::internal("default_get did not return a value"));
            }
        };
        let context = recs.env().context();
        // active_res_ids = parse_res_ids(context.get('active_ids'), self.env)
        let active_ids = context.get("active_ids").cloned().unwrap_or(Value::Null);
        let active_res_ids = parse_res_ids(&active_ids, recs.env())?;
        if field_names.iter().any(|name| name == "res_ids") {
            if !active_res_ids.is_empty() && (active_res_ids.len() as i64) <= _BATCH_SIZE {
                // res['res_ids'] = f"{context['active_ids']}"
                res.insert("res_ids".to_string(), res_ids_repr(context.get("active_ids").cloned().unwrap_or(Value::Null).as_slice().unwrap_or_default().to_vec()));
            } else if active_res_ids.is_empty() {
                let active_id = context.get("active_id").cloned().unwrap_or(Value::Null);
                if active_id.is_truthy() {
                    // res['res_ids'] = f"{[context['active_id']]}"
                    res.insert("res_ids".to_string(), res_ids_repr(vec![active_id]));
                }
            }
        }
        // res_model = context.get('active_model') or context.get('params', {}).get('active_model', False)
        let from_params = context
            .get("params")
            .and_then(|params| params.get("active_model"))
            .cloned()
            .unwrap_or(Value::Bool(false));
        let res_model = match context.get("active_model") {
            Some(active_model) if active_model.is_truthy() => active_model.clone(),
            _ => from_params,
        };
        if field_names.iter().any(|name| name == "res_model") {
            res.insert("res_model".to_string(), res_model);
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `_default_plan_on_demand_user_id(self)`: the `default=lambda self:
    /// self.env.user` of `plan_on_demand_user_id` (a default method returns
    /// the id `Value`, contract §13).
    pub async fn _default_plan_on_demand_user_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.env.user`
        let user = recs.env().user();
        Ok(Ret::Value(super::id_or_false(&user)?))
    }
}

method! {
    /// `get_model_options(self)` (mail_activity_schedule.py:333), `@api.readonly`
    /// + `@api.model`: return a list of valid models for a user to define an
    /// activity on.
    pub async fn get_model_options(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut functional_models = Vec::new();
        // for model in self.env['ir.model'].sudo().search(
        //     ['&', ('is_mail_activity', '=', True), ('transient', '=', False)])
        let models = recs
            .model("ir.model")
            .sudo(true)
            .search(
                &v!(["&", v!(["is_mail_activity", "=", true]), v!(["transient", "=", false])]),
                0,
                None,
                None,
            )
            .await?;
        for model in models.iter() {
            // if model.has_access('read')
            if model.has_access("read").await? {
                functional_models.push(model.get("model").await?);
            }
        }
        Ok(Ret::Value(Value::from_vec(functional_models)))
    }
}

// ------------------------------------------------------------
// PLAN-BASED SCHEDULING API
// ------------------------------------------------------------

method! {
    /// `action_schedule_plan(self)` (mail_activity_schedule.py:348): schedule
    /// the activities of the plan on every applied-on record, and announce the
    /// plan start on each thread.
    pub async fn action_schedule_plan(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // if not self.res_model: raise ValueError(...)
        let res_model = recs.get("res_model").await?;
        if !res_model.is_truthy() {
            return Err(OdooError::internal("Plan-based scheduling are available only on documents."));
        }
        // applied_on = self._get_applied_on_records()
        let applied_on_value = super::ret_value(
            recs.call("_get_applied_on_records", &[], &Object::new()).await?,
            "_get_applied_on_records",
        )?;
        let applied_on = applied_on_of_value(recs, &applied_on_value)?;
        let applied_on = match applied_on {
            Some(applied_on) => applied_on,
            None => recs.model(res_model.as_str().unwrap_or_default()),
        };
        let plan = recs.recs("plan_id").await?;
        let plan_name = plan.get("name").await?;
        let mut activities_vals_list: Vec<Object> = Vec::new();
        for record in applied_on.iter() {
            // body = _('The plan "%(plan_name)s" has been started', plan_name=self.plan_id.name)
            let mut body = format!("The plan \"{}\" has been started", plan_name);
            let mut activity_descriptions: Vec<Value> = Vec::new();
            // for template in self._plan_filter_activity_templates_to_schedule():
            let templates_value = super::ret_value(
                recs.call("_plan_filter_activity_templates_to_schedule", &[], &Object::new()).await?,
                "_plan_filter_activity_templates_to_schedule",
            )?;
            let templates = templates_of_value(recs, &templates_value)?;
            for template in templates.iter() {
                // responsible = template._determine_responsible(
                //     self.plan_on_demand_user_id, self.activity_user_id_fname, record,
                //     on_demand_role=self.plan_on_demand_role_id,
                // )['responsible']
                let responsible = super::ret_value(
                    template
                        .call(
                            "_determine_responsible",
                            &[
                                super::rec_ids_value(&recs.recs("plan_on_demand_user_id").await?)?,
                                recs.get("activity_user_id_fname").await?,
                                super::rec_ids_value(&record)?,
                            ],
                            &vals! {"on_demand_role": super::rec_ids_value(&recs.recs("plan_on_demand_role_id").await?)?},
                        )
                        .await?,
                    "_determine_responsible",
                )?
                .get("responsible")
                .cloned()
                .unwrap_or(Value::Bool(false));
                let responsible_user = recs
                    .model("res.users")
                    .browse(super::ids_of_value(&responsible));
                // if template.responsible_type == 'role': role = template.role_id
                // elif template.responsible_type == 'on_demand': role = self.plan_on_demand_role_id
                // else: role = self.env['res.role']
                let responsible_type = template.get("responsible_type").await?;
                let role = if responsible_type == v!("role") {
                    template.recs("role_id").await?
                } else if responsible_type == v!("on_demand") {
                    recs.recs("plan_on_demand_role_id").await?
                } else {
                    recs.model("res.role")
                };
                // date_deadline = template._get_date_deadline(self.plan_date)
                let date_deadline = super::ret_value(
                    template
                        .call("_get_date_deadline", &[recs.get("plan_date").await?], &Object::new())
                        .await?,
                    "_get_date_deadline",
                )?;
                // activities_vals_list.extend(record._activity_schedule_create_vals(...))
                let create_kwargs = vals! {
                    "activity_type_id": super::id_or_false(&template.recs("activity_type_id").await?)?,
                    "activity_plan_id": super::id_or_false(&template.recs("plan_id").await?)?,
                    "automated": false,
                    "date_deadline": date_deadline.clone(),
                    "summary": template.get("summary").await?,
                    "note": template.get("note").await?,
                    "user_id": responsible.clone(),
                    "role_id": super::id_or_false(&role)?,
                    "activity_template_id": template.id()?.to_value(),
                };
                let create_vals = super::ret_value(
                    record.call("_activity_schedule_create_vals", &[], &create_kwargs).await?,
                    "_activity_schedule_create_vals",
                )?;
                for vals in create_vals.as_slice().unwrap_or_default() {
                    activities_vals_list.push(vals.as_object().cloned().unwrap_or_default());
                }
                // activity_descriptions.append(_(
                //     '%(activity)s, assigned to %(name)s, due on the %(deadline)s',
                //     activity=template.summary or template.activity_type_id.name,
                //     name=responsible.name, deadline=format_date(self.env, date_deadline)))
                let activity = match template.get("summary").await? {
                    summary if summary.is_truthy() => summary,
                    _ => template.recs("activity_type_id").await?.get("name").await?,
                };
                let name = responsible_user.get("name").await?;
                let deadline = odoo_orm::lang::format_date(recs, &date_deadline, None, None).await?;
                activity_descriptions.push(Value::from(format!(
                    "{activity}, assigned to {name}, due on the {deadline}"
                )));
            }

            // if activity_descriptions: body += '<ul><li>...</li></ul>'
            if !activity_descriptions.is_empty() {
                body.push_str(&format!(
                    "<ul>{}</ul>",
                    activity_descriptions
                        .iter()
                        .map(|description| format!("<li>{description}</li>"))
                        .collect::<Vec<_>>()
                        .join("")
                ));
            }
            // record.message_post(body=body)
            record.call("message_post", &[], &vals! {"body": body}).await?;
        }
        // self.env['mail.activity'].with_context(clean_context(self.env.context)).create(activities_vals_list)
        recs.model("mail.activity")
            .with_context(ContextReplace(odoo_tools::misc::clean_context(recs.env().context())))
            .create(activities_vals_list)
            .await?;

        // if len(applied_on) == 1: return {'type': 'ir.actions.client', 'tag': 'soft_reload'}
        if applied_on.len() == 1 {
            return Ok(Ret::Value(v!({"type": "ir.actions.client", "tag": "soft_reload"})));
        }
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "res_model": res_model,
            "name": "Launch Plans",
            "view_mode": "list,form",
            "target": "current",
            "domain": Value::from_vec(vec![v!(["id", "in", Value::from_vec(
                applied_on.ids().iter().map(Id::to_value).collect::<Vec<_>>()
            )])]),
        })))
    }
}

method! {
    /// `_check_plan_templates_error(self, applied_on)` (mail_activity_schedule.py:403):
    /// the errors the responsible determination of each template gives for the
    /// applied-on records (empty strings are filtered out by `filter(None, ...)`).
    pub async fn _check_plan_templates_error(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        recs.ensure_one()?;
        check_plan_templates(recs, args, kwargs, "error").await
    }
}

method! {
    /// `_check_plan_templates_warning(self, applied_on)` (mail_activity_schedule.py:413):
    /// the warnings the responsible determination of each template gives for
    /// the applied-on records (empty strings are filtered out by
    /// `filter(None, ...)`).
    pub async fn _check_plan_templates_warning(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        recs.ensure_one()?;
        check_plan_templates(recs, args, kwargs, "warning").await
    }
}

/// The body of `_check_plan_templates_error` / `_check_plan_templates_warning`
/// (the only difference is the key of the `_determine_responsible` dict).
async fn check_plan_templates(recs: &Records, args: &[Value], kwargs: &Object, key: &str) -> OdooResult<Ret> {
    let mut p = Params::new(args, kwargs);
    let applied_on_value: Value = p
        .opt("applied_on")?
        .ok_or_else(|| OdooError::internal("_check_plan_templates_error() missing 1 required positional argument: 'applied_on'"))?;
    p.done()?;
    // Python: `for record in applied_on` — a falsy argument is the `None`
    // `_get_applied_on_records` gives without a res_model (a TypeError there)
    let applied_on = applied_on_of_value(recs, &applied_on_value)?
        .ok_or_else(|| OdooError::internal("'NoneType' object is not iterable"))?;
    // for activity_template in self.plan_id.template_ids for record in applied_on
    let template_ids = recs.recs("plan_id").await?.recs("template_ids").await?;
    let templates = templates_of_value(recs, &super::rec_ids_value(&template_ids)?)?;
    let mut results = Vec::new();
    for template in templates.iter() {
        for record in applied_on.iter() {
            let determined = super::ret_value(
                template
                    .call(
                        "_determine_responsible",
                        &[
                            super::rec_ids_value(&recs.recs("plan_on_demand_user_id").await?)?,
                            recs.get("activity_user_id_fname").await?,
                            super::rec_ids_value(&record)?,
                        ],
                        &vals! {"on_demand_role": super::rec_ids_value(&recs.recs("plan_on_demand_role_id").await?)?},
                    )
                    .await?,
                "_determine_responsible",
            )?;
            // filter(None, [...]) — the falsy errors / warnings are dropped
            let value = determined.get(key).cloned().unwrap_or(Value::Bool(false));
            if value.is_truthy() {
                results.push(value);
            }
        }
    }
    Ok(Ret::Value(Value::from_vec(results)))
}

// ------------------------------------------------------------
// ACTIVITY-BASED SCHEDULING API
// ------------------------------------------------------------

method! {
    /// `action_schedule_activities(self)` (mail_activity_schedule.py:427):
    /// schedule the activities of the wizard (no return value).
    pub async fn action_schedule_activities(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // self._action_schedule_activities()
        recs.call("_action_schedule_activities", args, kwargs).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_schedule_activities_done(self)` (mail_activity_schedule.py:430):
    /// schedule the activities and mark them done immediately.
    pub async fn action_schedule_activities_done(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // self._action_schedule_activities().action_done()
        let activities = super::ret_records_of(
            recs.call("_action_schedule_activities", args, kwargs).await?,
            recs,
        );
        activities.call("action_done", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_action_schedule_activities(self)` (mail_activity_schedule.py:433):
    /// schedule the activities of the wizard on the applied-on records (or as
    /// a personal activity without a res_model).
    pub async fn _action_schedule_activities(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let res_model = recs.get("res_model").await?;
        // if not self.res_model: return self._action_schedule_activities_personal()
        if !res_model.is_truthy() {
            return recs.call("_action_schedule_activities_personal", &[], &Object::new()).await;
        }
        // records = self._get_applied_on_records()
        let applied_on_value = super::ret_value(
            recs.call("_get_applied_on_records", &[], &Object::new()).await?,
            "_get_applied_on_records",
        )?;
        let applied_on = applied_on_of_value(recs, &applied_on_value)?;
        let records = match applied_on {
            Some(records) => records,
            None => recs.model(res_model.as_str().unwrap_or_default()),
        };
        // is_single_call = self.activity_category == 'phonecall' and len(records) == 1
        let is_single_call =
            recs.get("activity_category").await? == v!("phonecall") && records.len() == 1;
        // activity_values = {...}
        let mut activity_values = vals! {
            "activity_type_id": super::id_or_false(&recs.recs("activity_type_id").await?)?,
            "automated": false,
            "summary": recs.get("summary").await?,
            "note": recs.get("note").await?,
            "user_id": super::id_or_false(&recs.recs("activity_user_id").await?)?,
            "role_id": super::id_or_false(&recs.recs("activity_role_id").await?)?,
            "date_deadline": recs.get("date_deadline").await?,
            "activity_user_id_fname": recs.get("activity_user_id_fname").await?,
        };
        // if is_single_call: activity_values['phone'] = self._get_phone_number_for_activity()
        if is_single_call {
            let phone = super::ret_value(
                recs.call("_get_phone_number_for_activity", &[], &Object::new()).await?,
                "_get_phone_number_for_activity",
            )?;
            activity_values.insert("phone".to_string(), phone);
        }
        // return records.activity_schedule(**activity_values)
        records.call("activity_schedule", &[], &activity_values).await
    }
}

method! {
    /// `_action_schedule_activities_personal(self)` (mail_activity_schedule.py:452):
    /// create a personal activity, without an applied-on record.
    pub async fn _action_schedule_activities_personal(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // if not self.activity_user_id: raise ValueError(...)
        if recs.recs("activity_user_id").await?.is_empty() {
            return Err(OdooError::internal("Scheduling personal activities requires an assigned user."));
        }
        // return self.env['mail.activity'].create({...})
        let activity = recs
            .model("mail.activity")
            .create(vec![vals! {
                "activity_type_id": super::id_or_false(&recs.recs("activity_type_id").await?)?,
                "automated": false,
                "date_deadline": recs.get("date_deadline").await?,
                "note": recs.get("note").await?,
                "res_id": false,
                "res_model_id": false,
                "summary": recs.get("summary").await?,
                "user_id": super::id_or_false(&recs.recs("activity_user_id").await?)?,
                "role_id": super::id_or_false(&recs.recs("activity_role_id").await?)?,
            }])
            .await?;
        Ok(Ret::Records(activity))
    }
}

// ------------------------------------------------------------
// TOOLS
// ------------------------------------------------------------

method! {
    /// `_get_phone_number(self, record)` (mail_activity_schedule.py:471): hook
    /// for phone modules to find the number.
    pub async fn _get_phone_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _record: Value = p.get("record", Value::Bool(false))?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `_get_phone_number_for_activity(self)` (mail_activity_schedule.py:475):
    /// hook for phone modules to prepare the number stored on the activity.
    pub async fn _get_phone_number_for_activity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(recs.get("phone").await?))
    }
}

method! {
    /// `_evaluate_res_ids(self)` (mail_activity_schedule.py:480): parse
    /// composer res_ids, which can be: an already valid list or tuple
    /// (generally in code), a list or tuple as a string (coming from actions).
    /// Void strings / missing values are evaluated as an empty list.
    ///
    /// :return: a list of IDs (empty list in case of falsy strings)
    pub async fn _evaluate_res_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // return parse_res_ids(self.res_ids, self.env) or []
        let res_ids = recs.get("res_ids").await?;
        let ids = parse_res_ids(&res_ids, recs.env())?;
        Ok(Ret::Value(Value::from_vec(
            ids.into_iter().map(Value::Int).collect::<Vec<_>>(),
        )))
    }
}

method! {
    /// `_get_applied_on_records(self)` (mail_activity_schedule.py:489): the
    /// records the wizard is applied on (`None` without a res_model). The
    /// registered form: `False` for `None`, else the recordset as
    /// `[model, [ids]]` (a `Value` cannot hold recordsets, contract §14; the
    /// plain ids would not tell `None` from an empty recordset) — decoded by
    /// [`applied_on_of_value`].
    pub async fn _get_applied_on_records(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // if not self.res_model: return None
        let res_model = recs.get("res_model").await?;
        if !res_model.is_truthy() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        // return self.env[self.res_model].browse(self._evaluate_res_ids())
        let ids = super::ret_value(
            recs.call("_evaluate_res_ids", &[], &Object::new()).await?,
            "_evaluate_res_ids",
        )?;
        let Some(model) = res_model.as_str() else {
            return Err(OdooError::internal("_get_applied_on_records: res_model is not a string"));
        };
        let records = recs
            .model(model)
            .browse(super::ids_of_value(&ids));
        Ok(Ret::Value(value_of_records(&records)))
    }
}

method! {
    /// `_get_plan_available_base_domain(self)` (mail_activity_schedule.py:494):
    /// the plans available for the scheduler. The registered form is the
    /// legacy domain list (`Domain.AND(...)` cannot travel in a `Value`).
    pub async fn _get_plan_available_base_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let company_id = super::id_or_false(&recs.recs("company_id").await?)?;
        let res_model = recs.get("res_model").await?;
        let domain = Domain::and_all(vec![
            // ['|', ('company_id', '=', False), ('company_id', '=', self.company_id.id)]
            Domain::or_all(vec![
                Domain::condition("company_id", "=", v!(false)),
                Domain::condition("company_id", "=", company_id),
            ]),
            // ['|', ('res_model', '=', False), ('res_model', '=', self.res_model)]
            Domain::or_all(vec![
                Domain::condition("res_model", "=", v!(false)),
                Domain::condition("res_model", "=", res_model),
            ]),
            // [('template_ids', '!=', False)]  # exclude plan without activities
            Domain::condition("template_ids", "!=", v!(false)),
        ]);
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_plan_filter_activity_templates_to_schedule(self)` (mail_activity_schedule.py:502):
    /// the templates whose activities are scheduled (hook for extension
    /// modules). The registered form is the recordset as ids.
    pub async fn _plan_filter_activity_templates_to_schedule(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // return self.plan_id.template_ids
        let templates = recs.recs("plan_id").await?.recs("template_ids").await?;
        Ok(Ret::Value(super::rec_ids_value(&templates)?))
    }
}

method! {
    /// `_get_activity_type_available_base_domain(self)` (mail_activity_schedule.py:505):
    /// the activity types available for the scheduler. The registered form is
    /// the legacy domain list.
    pub async fn _get_activity_type_available_base_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let res_model = recs.get("res_model").await?;
        let domain = Domain::or_all(vec![
            Domain::condition("res_model", "=", v!(false)),
            Domain::condition("res_model", "=", res_model),
        ]);
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_onchange_activity_user_id(self)` (mail_activity_schedule.py:513),
    /// `@api.onchange('activity_user_id', 'activity_type_id')`: check the
    /// assigned user may create messages (documents) on the target model.
    pub async fn _onchange_activity_user_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // if self.activity_category != "upload_file": return
        if recs.get("activity_category").await? != v!("upload_file") {
            return Ok(Ret::None);
        }
        let activity_user = recs.recs("activity_user_id").await?;
        let model = recs.get("res_model").await?;
        if model.is_truthy() && !activity_user.is_empty() {
            let Some(model) = model.as_str() else {
                return Err(OdooError::internal("_onchange_activity_user_id: res_model is not a string"));
            };
            let mut accessible = false;
            // thread = self.with_user(activity_user).env[model].browse(self._evaluate_res_ids())
            let thread = recs
                .with_user(activity_user.id()?.as_i64().unwrap_or_default())
                .env()
                .model(model)
                .browse(super::ids_of_value(&super::ret_value(
                    recs.call("_evaluate_res_ids", &[], &Object::new()).await?,
                    "_evaluate_res_ids",
                )?));
            // for domain, operation in thread._mail_get_operation_for_mail_message_operation('create'):
            let operations = super::ret_value(
                thread
                    .call("_mail_get_operation_for_mail_message_operation", &[v!("create")], &Object::new())
                    .await?,
                "_mail_get_operation_for_mail_message_operation",
            )?;
            for pair in operations.as_slice().unwrap_or_default() {
                let Some(items) = pair.as_slice() else {
                    return Err(OdooError::internal(
                        "_mail_get_operation_for_mail_message_operation should give (domain, operation) pairs",
                    ));
                };
                let operation = items.get(1).map(|value| value.to_string()).unwrap_or_default();
                let domain = Domain::new(items.first().unwrap_or(&Value::Bool(false)))?;
                // if thread.sudo().filtered_domain(domain): accessible = thread.has_access(operation); break
                if !thread.sudo(true).filtered_domain(&domain).await?.is_empty() {
                    accessible = thread.has_access(&operation).await?;
                    break;
                }
            }
            if !accessible {
                // raise UserError(_("Selected user '%(user)s' cannot upload documents on
                //     model '%(model)s'", model=model, user=activity_user.display_name))
                let display_name = activity_user.get("display_name").await?;
                return Err(OdooError::user(format!(
                    "Selected user '{display_name}' cannot upload documents on model '{model}'",
                )));
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Helpers of the file: the recordset encodings of the dynamic calls.
// ---------------------------------------------------------------------------

/// A recordset encoded to travel through a dynamic call: `[model, [ids]]` (a
/// `Value` cannot hold a recordset, contract §14; the receiver decodes it with
/// [`records_of_value`] on the model it knows).
pub(crate) fn value_of_records(recs: &Records) -> Value {
    v!([
        recs.model_name(),
        Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>()),
    ])
}

/// A recordset that travelled through a dynamic call as `[model, [ids]]` (see
/// [`value_of_records`]); a falsy value reads as no record (`None` of
/// `_get_applied_on_records`).
pub(crate) fn records_of_value(recs: &Records, value: &Value) -> OdooResult<Option<Records>> {
    let Some(parts) = value.as_slice().filter(|parts| parts.len() == 2) else {
        if value.is_truthy() {
            return Err(OdooError::internal(format!(
                "expected a recordset as [model, ids], got {}",
                value.py_repr()
            )));
        }
        return Ok(None);
    };
    let Some(model_name) = parts[0].as_str() else {
        return Err(OdooError::internal(format!(
            "expected a model name in {}, got {}",
            value.py_repr(),
            parts[0].py_repr()
        )));
    };
    if !recs.env().contains_model(model_name) {
        return Err(OdooError::internal(format!("KeyError: {model_name}")));
    }
    Ok(Some(recs.env().model(model_name).browse(super::ids_of_value(&parts[1]))))
}

/// The records `_get_applied_on_records` stands for (`None` reads as no
/// record).
pub(crate) fn applied_on_of_value(recs: &Records, value: &Value) -> OdooResult<Option<Records>> {
    records_of_value(recs, value)
}

/// The templates `self.plan_id.template_ids` stands for (the recordset travels
/// as ids through the dynamic call of
/// `_plan_filter_activity_templates_to_schedule`).
pub(crate) fn templates_of_value(recs: &Records, value: &Value) -> OdooResult<Records> {
    Ok(recs
        .model("mail.activity.plan.template")
        .browse(super::ids_of_value(value)))
}

/// The classes of this unit file, for `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailActivitySchedule)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = MailActivitySchedule;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.activity.schedule"));
        assert_eq!(meta.description.as_deref(), Some("Activity schedule plan Wizard"));
        assert!(meta.transient);
        assert_eq!(_BATCH_SIZE, 500);
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailActivitySchedule.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "res_model_id",
                "res_model",
                "res_ids",
                "is_batch_mode",
                "company_id",
                "error",
                "has_error",
                "warning",
                "has_warning",
                "plan_available_ids",
                "plan_id",
                "plan_has_user_on_demand",
                "plan_schedule_line_ids",
                "plan_on_demand_user_id",
                "plan_on_demand_role_id",
                "plan_date",
                "activity_type_available_ids",
                "activity_type_id",
                "activity_category",
                "date_deadline",
                "summary",
                "phone",
                "note",
                "activity_user_id",
                "activity_role_id",
                "activity_user_id_fname",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // res_model_id: compute with sudo, precompute, stored, writable
        let res_model_id = field("res_model_id");
        assert_eq!(res_model_id.comodel(), Some("ir.model"));
        assert_eq!(res_model_id.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_res_model_id"));
        assert_eq!(res_model_id.compute_sudo, Some(true));
        assert_eq!(res_model_id.precompute, Some(true));
        assert_eq!(res_model_id.readonly, Some(false));
        assert_eq!(res_model_id.required, Some(false));
        assert_eq!(res_model_id.store, Some(true));
        // res_ids: stored precomputed text
        let res_ids = field("res_ids");
        assert_eq!(res_ids.ty, odoo_orm::fields::FieldType::Text);
        assert_eq!(res_ids.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_res_ids"));
        assert_eq!(res_ids.precompute, Some(true));
        // plan_id: domain expression, stored, writable
        let plan_id = field("plan_id");
        assert_eq!(plan_id.comodel(), Some("mail.activity.plan"));
        let odoo_orm::fields::FieldArgs::Many2one { domain: DomainSpec::Expr(expr), .. } = &plan_id.args else {
            panic!("plan_id is a Many2one with an Expr domain");
        };
        assert_eq!(expr, "[('id', 'in', plan_available_ids)]");
        assert_eq!(plan_id.store, Some(true));
        assert_eq!(plan_id.readonly, Some(false));
        // plan_has_user_on_demand: related
        assert_eq!(field("plan_has_user_on_demand").related.as_deref(), Some("plan_id.has_user_on_demand"));
        // plan_schedule_line_ids: the one2many of the line model
        let lines = field("plan_schedule_line_ids");
        let odoo_orm::fields::FieldArgs::One2many { comodel, inverse_name, .. } = &lines.args else {
            panic!("plan_schedule_line_ids is an One2many");
        };
        assert_eq!(comodel.as_deref(), Some("mail.activity.schedule.line"));
        assert_eq!(inverse_name.as_deref(), Some("activity_schedule_id"));
        // plan_on_demand_user_id: default method
        let plan_on_demand_user_id = field("plan_on_demand_user_id");
        assert_eq!(plan_on_demand_user_id.comodel(), Some("res.users"));
        assert_eq!(
            plan_on_demand_user_id.default.as_ref().and_then(|d| d.as_name()),
            Some("_default_plan_on_demand_user_id")
        );
        // activity_type_id: model domain expression, set null
        let activity_type_id = field("activity_type_id");
        let odoo_orm::fields::FieldArgs::Many2one { domain: DomainSpec::Expr(expr), ondelete, .. } = &activity_type_id.args else {
            panic!("activity_type_id is a Many2one with an Expr domain");
        };
        assert_eq!(expr, "['|', ('res_model', '=', False), ('res_model', '=', res_model)]");
        assert_eq!(ondelete.as_deref(), Some("set null"));
        // activity_category: related selection, readonly
        let activity_category = field("activity_category");
        assert!(matches!(&activity_category.args, odoo_orm::fields::FieldArgs::Selection { selection: Some(SelectionSpec::Static(pairs)), .. } if pairs.is_empty()));
        assert_eq!(activity_category.related.as_deref(), Some("activity_type_id.category"));
        assert_eq!(activity_category.readonly, Some(true));
        // phone: compute_sudo=False
        assert_eq!(field("phone").compute_sudo, Some(false));
        // note: sanitize_style
        let note = field("note");
        assert_eq!(note.ty, odoo_orm::fields::FieldType::Html);
        assert!(matches!(&note.args, odoo_orm::fields::FieldArgs::Html { sanitize_style: Some(true), .. }));
        // activity_user_id: the static domain of the lambda
        let activity_user_id = field("activity_user_id");
        let odoo_orm::fields::FieldArgs::Many2one { domain: DomainSpec::Static(domain), .. } = &activity_user_id.args else {
            panic!("activity_user_id is a Many2one with a Static domain");
        };
        assert_eq!(domain, &v!([v!(["share", "=", false]), v!(["role", "!=", "light_user"])]));
        // error / warning: computed html fields without a string
        let error = field("error");
        assert_eq!(error.ty, odoo_orm::fields::FieldType::Html);
        assert_eq!(error.string, None); // Python gives no string: the stem default
        assert_eq!(error.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_error"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailActivitySchedule.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "default_get",
                "_default_plan_on_demand_user_id",
                "_compute_res_model_id",
                "_compute_res_ids",
                "_compute_company_id",
                "_compute_error",
                "_compute_is_batch_mode",
                "_compute_plan_available_ids",
                "_compute_plan_id",
                "_onchange_plan_id",
                "_compute_plan_date",
                "_compute_plan_schedule_line_ids",
                "_compute_activity_type_available_ids",
                "_compute_activity_type_id",
                "_onchange_activity_type_id",
                "_compute_date_deadline",
                "_compute_summary",
                "_compute_phone",
                "_compute_note",
                "_compute_activity_user_id",
                "_compute_activity_role_id",
                "_check_consistency",
                "_check_res_ids",
                "get_model_options",
                "action_schedule_plan",
                "_check_plan_templates_error",
                "_check_plan_templates_warning",
                "action_schedule_activities",
                "action_schedule_activities_done",
                "_action_schedule_activities",
                "_action_schedule_activities_personal",
                "_get_phone_number",
                "_get_phone_number_for_activity",
                "_evaluate_res_ids",
                "_get_applied_on_records",
                "_get_plan_available_base_domain",
                "_plan_filter_activity_templates_to_schedule",
                "_get_activity_type_available_base_domain",
                "_onchange_activity_user_id",
            ]
        );
        let method = |name: &str| methods.iter().find(|m| m.name == name).unwrap();
        // @api.model
        assert!(method("default_get").flags.model);
        assert!(method("get_model_options").flags.model);
        // @api.readonly
        assert!(method("get_model_options").flags.readonly);
        // @api.depends(...)
        assert_eq!(method("_compute_res_model_id").flags.depends, vec!["res_model"]);
        assert_eq!(method("_compute_company_id").flags.depends, vec!["res_model_id", "res_ids"]);
        assert_eq!(
            method("_compute_error").flags.depends,
            vec![
                "company_id",
                "res_model_id",
                "res_ids",
                "plan_id",
                "plan_on_demand_user_id",
                "plan_on_demand_role_id",
                "plan_available_ids",
                "activity_type_id",
                "activity_user_id",
            ]
        );
        // @api.depends_context(...)
        assert_eq!(method("_compute_res_ids").flags.depends_context, vec!["active_ids"]);
        assert_eq!(method("_compute_plan_id").flags.depends_context, vec!["plan_mode"]);
        assert_eq!(method("_compute_plan_id").flags.depends, vec!["plan_available_ids"]);
        // @api.onchange(...)
        assert_eq!(method("_onchange_plan_id").flags.onchange, vec!["plan_id"]);
        assert_eq!(method("_onchange_activity_user_id").flags.onchange, vec!["activity_user_id", "activity_type_id"]);
        // @api.constrains(...)
        assert_eq!(
            method("_check_consistency").flags.constrains,
            vec!["res_model_id", "res_ids", "plan_id", "plan_on_demand_user_id", "activity_type_id", "activity_user_id"]
        );
        assert_eq!(method("_check_res_ids").flags.constrains, vec!["res_ids"]);
    }

    /// `parse_res_ids` (mail/tools/parser.py:10): the valid shapes and the
    /// ValidationError cases.
    #[test]
    fn test_parse_res_ids() {
        let registry = odoo_orm::registry::Registry::init("test_db", Vec::new());
        let env = odoo_orm::environments::Environment::null_cursor(Arc::new(registry));
        // an already valid list of ids
        assert_eq!(parse_res_ids(&v!([1, 2, 3]), &env).unwrap(), vec![1, 2, 3]);
        assert_eq!(parse_res_ids(&v!([1]), &env).unwrap(), vec![1]);
        // Python `bool` is an `int` subclass: the booleans pass `is_list_of(.., int)`
        assert_eq!(parse_res_ids(&v!([true, false]), &env).unwrap(), vec![1, 0]);
        // falsy values: an empty list
        assert!(parse_res_ids(&Value::Null, &env).unwrap().is_empty());
        assert!(parse_res_ids(&Value::Bool(false), &env).unwrap().is_empty());
        assert!(parse_res_ids(&v!([]), &env).unwrap().is_empty());
        assert!(parse_res_ids(&v!(""), &env).unwrap().is_empty());
        // a list of ids as a string (from the actions), a tuple as a string
        assert_eq!(parse_res_ids(&v!("[1, 2, 3]"), &env).unwrap(), vec![1, 2, 3]);
        assert_eq!(parse_res_ids(&v!("(4,)"), &env).unwrap(), vec![4]);
        // invalid strings and types
        assert!(parse_res_ids(&v!("nonsense"), &env).is_err());
        assert!(parse_res_ids(&v!("[1, 'a']"), &env).is_err());
        assert!(parse_res_ids(&v!("{'a': 1}"), &env).is_err());
        assert!(parse_res_ids(&v!(3), &env).is_err());
    }

    /// The `res_ids` Text field format (`f"{context['active_ids']}"`): the
    /// Python list repr.
    #[test]
    fn test_res_ids_repr() {
        assert_eq!(res_ids_repr(vec![v!(1), v!(2), v!(3)]).to_string(), "[1, 2, 3]");
        assert_eq!(res_ids_repr(vec![v!(42)]).to_string(), "[42]");
    }

    /// The legacy forms of the two available-base domains
    /// (`Domain.AND` / `Domain.OR` cannot travel in a `Value`).
    #[test]
    fn test_available_base_domains() {
        let domain = Domain::and_all(vec![
            Domain::or_all(vec![
                Domain::condition("company_id", "=", v!(false)),
                Domain::condition("company_id", "=", v!(3)),
            ]),
            Domain::or_all(vec![
                Domain::condition("res_model", "=", v!(false)),
                Domain::condition("res_model", "=", v!("crm.lead")),
            ]),
            Domain::condition("template_ids", "!=", v!(false)),
        ]);
        assert_eq!(
            Value::from_vec(domain.iter_legacy()),
            v!([
                "&", "&",
                "|", v!(["company_id", "=", false]), v!(["company_id", "=", 3]),
                "|", v!(["res_model", "=", false]), v!(["res_model", "=", "crm.lead"]),
                v!(["template_ids", "!=", false]),
            ]),
        );
        let domain = Domain::or_all(vec![
            Domain::condition("res_model", "=", v!(false)),
            Domain::condition("res_model", "=", v!("crm.lead")),
        ]);
        assert_eq!(
            Value::from_vec(domain.iter_legacy()),
            v!(["|", v!(["res_model", "=", false]), v!(["res_model", "=", "crm.lead"])]),
        );
    }
}
