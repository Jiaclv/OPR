//! Port of the `MailActivity` model of
//! `odoo/addons/mail/models/mail_activity.py` (unit mail-mdl-ir_ui_menu): the
//! model description (`mail.activity`), `default_get`, the activity-type
//! defaults, `_compute_state_from_date`, `_get_todo_activities_by_user`,
//! `_classify_by_model`, `_gc_delete_old_overdue_activities` and
//! `_get_activity_done_message_extra_values`. The other methods of the class
//! live in the sibling modules `mail_activity_computes` (the compute methods),
//! `mail_activity_access` (the `_search` / `res_access_*` machinery),
//! `mail_activity_crud` (create/write/unlink) and `mail_activity_actions` (the
//! business methods).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::fields::{DomainSpec, IndexSpec, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;

/// The fields declared with `allow_sudo_search=True`
/// (mail_activity.py:62-150). The Python helper `allow_sudo_search`
/// (ir_attachment.py:69, imported by mail_activity.py) reads the
/// `allow_sudo_search` attribute of each field; the port reads this list (a
/// `FieldDef` has no slot for the extra parameter) — the same convention as
/// the port of `ir.attachment`.
pub const ALLOW_SUDO_SEARCH_FIELDS: [&str; 13] = [
    "res_model_id",
    "res_model",
    "res_id",
    "activity_type_id",
    "activity_category",
    "activity_plan_id",
    "activity_template_id",
    "date_deadline",
    "date_done",
    "automated",
    "technical_usage",
    "user_id",
    "active",
];

/// `SECURITY_FIELDS` (mail_activity.py:21): the fields the custom access
/// rules of `_search` fetch to check the related documents.
pub const SECURITY_FIELDS: [&str; 3] = ["res_model", "res_id", "user_id"];

/// `_logger = logging.getLogger(__name__)` (mail_activity.py:20).
pub(crate) fn _logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.mail.models.mail_activity")
}

/// `class MailActivity(models.Model)` (mail_activity.py:24): an actual
/// activity to perform. Activities are linked to documents using res_id and
/// res_model_id fields. Activities have a deadline that can be used in kanban
/// view to display a status. Once done activities are unlinked and a message
/// is posted. This message has a new activity_type_id field that indicates
/// the activity linked to the message.
pub struct MailActivity;

impl ModelDef for MailActivity {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // _name = 'mail.activity', _description = 'Activity',
        // _order = 'date_deadline ASC, id ASC', _rec_name = 'summary'
        // (`_access_domain_heavy = True` has no slot in `ModelMeta`; see the
        // status file.)
        ModelMeta::new("mail.activity")
            .description("Activity")
            .order("date_deadline ASC, id ASC")
            .rec_name("summary")
            // _check_res_id_is_set_if_model = models.Constraint(...): if model, valid res_id
            .sql_constraint(SqlConstraint::new(
                "_check_res_id_is_set_if_model",
                "CHECK(\n            (COALESCE(res_model, '') <> '' AND (res_id IS NOT NULL AND res_id != 0)) OR\n            (COALESCE(res_model, '') = '' AND (res_id IS NULL OR res_id = 0))\n        )",
                "Activities have to be linked to records with a not null res_id.",
            ))
            // _check_user_id_is_set_if_model = models.Constraint(...): if no model, user_id is required
            .sql_constraint(SqlConstraint::new(
                "_check_user_id_is_set_if_model",
                "CHECK(\n            (COALESCE(res_model, '') <> '' OR user_id IS NOT NULL)\n        )",
                "Activities must be assigned if not attached to a document.",
            ))
            // _unassigned_role_idx = models.Index("(role_id) WHERE user_id IS NULL")
            .index(odoo_orm::table_objects::TableObject::index(
                "_unassigned_role_idx",
                "(role_id) WHERE user_id IS NULL",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // owner
            // res_model_id = fields.Many2one('ir.model', 'Document Model', index=True,
            //     ondelete='cascade', required=False)
            FieldDef::many2one("res_model_id", "ir.model").string("Document Model").index(true).ondelete("cascade"),
            // res_model = fields.Char('Related Document Model', index=True,
            //     related='res_model_id.model', precompute=True, store=True, readonly=True)
            FieldDef::char("res_model")
                .string("Related Document Model")
                .index(true)
                .related("res_model_id.model")
                .precompute(true)
                .store(true)
                .readonly(true),
            // res_model_name = fields.Char(string='Model', related='res_model_id.display_name')
            FieldDef::char("res_model_name").string("Model").related("res_model_id.display_name"),
            // res_id = fields.Many2oneReference(string='Related Document ID',
            //     index=True, model_field='res_model')
            FieldDef::many2one_reference("res_id").string("Related Document ID").index(true).model_field("res_model"),
            // res_name = fields.Char('Document Name', compute='_compute_res_name',
            //     compute_sudo=True, store=True, readonly=True)
            FieldDef::char("res_name")
                .string("Document Name")
                .compute("_compute_res_name")
                .compute_sudo(true)
                .store(true)
                .readonly(true),
            // res_access_read = fields.Boolean(groups=fields.NO_ACCESS,
            //     compute=lambda self: self._compute_res_access('read'),
            //     search=lambda self, operator, value: self._search_res_access('read', operator),
            //     compute_sudo=True, depends_context=('uid',)) — the lambdas are
            // given as named methods (`_compute_res_access_read`, ...).
            res_access_field("read"),
            res_access_field("write"),
            res_access_field("create"),
            res_access_field("unlink"),
            // activity
            // activity_type_id = fields.Many2one('mail.activity.type', string='Activity Type',
            //     domain="['|', ('res_model', '=', False), ('res_model', '=', res_model)]",
            //     ondelete='restrict', index='btree_not_null', default=_default_activity_type)
            FieldDef::many2one("activity_type_id", "mail.activity.type")
                .string("Activity Type")
                .domain(DomainSpec::Expr(
                    "['|', ('res_model', '=', False), ('res_model', '=', res_model)]".to_string(),
                ))
                .ondelete("restrict")
                .index(IndexSpec::BTreeNotNull)
                .default("_default_activity_type"),
            // activity_category = fields.Selection(related='activity_type_id.category', readonly=True)
            FieldDef::selection("activity_category", SelectionSpec::Static(Vec::new()))
                .related("activity_type_id.category")
                .readonly(true),
            // activity_decoration = fields.Selection(related='activity_type_id.decoration_type', readonly=True)
            FieldDef::selection("activity_decoration", SelectionSpec::Static(Vec::new()))
                .related("activity_type_id.decoration_type")
                .readonly(true),
            // icon = fields.Char('Icon', related='activity_type_id.icon', readonly=True)
            FieldDef::char("icon").string("Icon").related("activity_type_id.icon").readonly(true),
            // activity_plan_id = fields.Many2one('mail.activity.plan', string='Plan',
            //     ondelete='set null', copy=False)
            FieldDef::many2one("activity_plan_id", "mail.activity.plan")
                .string("Plan")
                .ondelete("set null")
                .copy(false),
            // activity_template_id = fields.Many2one('mail.activity.plan.template',
            //     string='Generated From', index='btree_not_null')
            FieldDef::many2one("activity_template_id", "mail.activity.plan.template")
                .string("Generated From")
                .index(IndexSpec::BTreeNotNull),
            // phone = fields.Char('Phone', compute='_compute_phone', readonly=False, store=True)
            FieldDef::char("phone").string("Phone").compute("_compute_phone").readonly(false).store(true),
            // summary = fields.Char('Summary', compute='_compute_summary', precompute=True,
            //     store=True, readonly=False)
            FieldDef::char("summary")
                .string("Summary")
                .compute("_compute_summary")
                .precompute(true)
                .store(true)
                .readonly(false),
            // note = fields.Html('Note', sanitize_style=True, compute='_compute_note',
            //     precompute=True, store=True, readonly=False)
            FieldDef::html("note")
                .string("Note")
                .html_option("sanitize_style", true)
                .compute("_compute_note")
                .precompute(true)
                .store(true)
                .readonly(false),
            // date_deadline = fields.Date('Due Date', index=True, required=True,
            //     compute='_compute_date_deadline', precompute=True, store=True, readonly=False)
            FieldDef::date("date_deadline")
                .string("Due Date")
                .index(true)
                .required(true)
                .compute("_compute_date_deadline")
                .precompute(true)
                .store(true)
                .readonly(false),
            // date_done = fields.Date('Done Date', compute='_compute_date_done', store=True)
            FieldDef::date("date_done").string("Done Date").compute("_compute_date_done").store(true),
            // feedback = fields.Text('Feedback')
            FieldDef::text("feedback").string("Feedback"),
            // automated = fields.Boolean('Automated activity', readonly=True, help=...)
            FieldDef::boolean("automated")
                .string("Automated activity")
                .readonly(true)
                .help("Indicates this activity has been created automatically and not by any user."),
            // technical_usage = fields.Selection([('none', 'Non Technical')], default='none',
            //     readonly=True, help="Technical identifier")
            FieldDef::selection(
                "technical_usage",
                SelectionSpec::Static(vec![("none".to_string(), "Non Technical".to_string())]),
            )
            .default(v!("none"))
            .readonly(true)
            .help("Technical identifier"),
            // attachment_ids = fields.Many2many('ir.attachment', 'activity_attachment_rel',
            //     'activity_id', 'attachment_id', string='Attachments', bypass_search_access=True)
            // Attachments are linked to a document through model / res_id and to the activity through this field.
            FieldDef::many2many("attachment_ids", "ir.attachment", "activity_attachment_rel", "activity_id", "attachment_id")
                .string("Attachments")
                .bypass_search_access(true),
            // user_id = fields.Many2one('res.users', 'Assigned to', index=True, required=False,
            //     ondelete='cascade', compute='_compute_user_id', precompute=True, store=True,
            //     readonly=False, domain=lambda self: [('share', '=', False), ('role', '!=', 'light_user')])
            // (the lambda ignores self: a static domain)
            FieldDef::many2one("user_id", "res.users")
                .string("Assigned to")
                .index(true)
                .ondelete("cascade")
                .compute("_compute_user_id")
                .precompute(true)
                .store(true)
                .readonly(false)
                .domain(DomainSpec::Static(v!([v!(["share", "=", false]), v!(["role", "!=", "light_user"])]))),
            // role_id = fields.Many2one('res.role', 'Role', index='btree_not_null',
            //     required=False, ondelete='set null', compute='_compute_role_id',
            //     precompute=True, store=True, readonly=False)
            FieldDef::many2one("role_id", "res.role")
                .string("Role")
                .index(IndexSpec::BTreeNotNull)
                .ondelete("set null")
                .compute("_compute_role_id")
                .precompute(true)
                .store(true)
                .readonly(false),
            // user_tz = fields.Selection(string='Timezone', related="user_id.tz", store=True)
            FieldDef::selection("user_tz", SelectionSpec::Static(Vec::new()))
                .string("Timezone")
                .related("user_id.tz")
                .store(true),
            // state = fields.Selection([('overdue', ...), ...], 'State', compute='_compute_state')
            FieldDef::selection(
                "state",
                SelectionSpec::Static(vec![
                    ("overdue".to_string(), "Overdue".to_string()),
                    ("today".to_string(), "Today".to_string()),
                    ("planned".to_string(), "Planned".to_string()),
                    ("done".to_string(), "Done".to_string()),
                ]),
            )
            .string("State")
            .compute("_compute_state"),
            // mail_template_ids = fields.Many2many(related='activity_type_id.mail_template_ids',
            //     readonly=True)
            FieldDef::many2many("mail_template_ids", "", "", "", "")
                .related("activity_type_id.mail_template_ids")
                .readonly(true),
            // can_write = fields.Boolean(compute='_compute_can_write') — used to hide buttons
            // if the current user has no access
            FieldDef::boolean("can_write").compute("_compute_can_write"),
            // active = fields.Boolean(default=True)
            FieldDef::boolean("active").default(v!(true)),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        use super::mail_activity_access;
        use super::mail_activity_actions;
        use super::mail_activity_computes;
        use super::mail_activity_crud;
        vec![
            // @api.model
            Method::new("default_get", mail_activity_crud::default_get).model(),
            // @api.model
            Method::new("_default_activity_type", _default_activity_type).model(),
            // @api.model
            Method::new("_default_activity_type_for_model", _default_activity_type_for_model).model(),
            // @api.depends('active')
            Method::new("_compute_date_done", mail_activity_computes::_compute_date_done).depends(&["active"]),
            // @api.depends('res_model', 'res_id')
            Method::new("_compute_res_name", mail_activity_computes::_compute_res_name)
                .depends(&["res_model", "res_id"]),
            // @api.depends('active', 'date_deadline')
            Method::new("_compute_state", mail_activity_computes::_compute_state)
                .depends(&["active", "date_deadline"]),
            // @api.depends('res_model', 'res_id', 'activity_type_id')
            Method::new("_compute_phone", mail_activity_computes::_compute_phone)
                .depends(&["res_model", "res_id", "activity_type_id"]),
            Method::new("_get_phone_numbers_by_activity", mail_activity_computes::_get_phone_numbers_by_activity),
            Method::new("_get_phone_number_from_record", mail_activity_computes::_get_phone_number_from_record),
            // @api.model
            Method::new("_compute_state_from_date", _compute_state_from_date).model(),
            // @api.depends('res_model', 'res_id', 'user_id')
            Method::new("_compute_can_write", mail_activity_computes::_compute_can_write)
                .depends(&["res_model", "res_id", "user_id"]),
            // @api.depends('activity_type_id')
            Method::new("_compute_date_deadline", mail_activity_computes::_compute_date_deadline)
                .depends(&["activity_type_id"]),
            Method::new("_compute_note", mail_activity_computes::_compute_note).depends(&["activity_type_id"]),
            Method::new("_compute_summary", mail_activity_computes::_compute_summary).depends(&["activity_type_id"]),
            Method::new("_compute_user_id", mail_activity_computes::_compute_user_id).depends(&["activity_type_id"]),
            Method::new("_compute_role_id", mail_activity_computes::_compute_role_id).depends(&["activity_type_id"]),
            Method::new("_compute_res_access", mail_activity_access::_compute_res_access),
            Method::new("_compute_res_access_read", mail_activity_access::_compute_res_access_read),
            Method::new("_compute_res_access_write", mail_activity_access::_compute_res_access_write),
            Method::new("_compute_res_access_create", mail_activity_access::_compute_res_access_create),
            Method::new("_compute_res_access_unlink", mail_activity_access::_compute_res_access_unlink),
            Method::new("_make_access_error_message", mail_activity_access::_make_access_error_message),
            Method::new("_get_todo_activities_by_user", _get_todo_activities_by_user),
            // @api.model_create_multi
            Method::new("create", mail_activity_crud::create).create_multi(),
            Method::new("write", mail_activity_crud::write),
            Method::new("unlink", mail_activity_crud::unlink),
            Method::new("_search", mail_activity_access::_search).model(),
            Method::new("_search_res_access", mail_activity_access::_search_res_access),
            Method::new("_search_res_access_read", mail_activity_access::_search_res_access_read),
            Method::new("_search_res_access_write", mail_activity_access::_search_res_access_write),
            Method::new("_search_res_access_create", mail_activity_access::_search_res_access_create),
            Method::new("_search_res_access_unlink", mail_activity_access::_search_res_access_unlink),
            // @api.depends('summary', 'activity_type_id')
            Method::new("_compute_display_name", mail_activity_computes::_compute_display_name)
                .depends(&["summary", "activity_type_id"]),
            Method::new("action_notify", mail_activity_actions::action_notify),
            Method::new("action_done", mail_activity_actions::action_done),
            Method::new("action_done_redirect_to_other", mail_activity_actions::action_done_redirect_to_other),
            Method::new("action_feedback", mail_activity_actions::action_feedback),
            Method::new("action_done_schedule_next", mail_activity_actions::action_done_schedule_next),
            Method::new("action_feedback_schedule_next", mail_activity_actions::action_feedback_schedule_next),
            Method::new("_action_done", mail_activity_actions::_action_done),
            // @api.readonly
            Method::new("action_close_dialog", mail_activity_actions::action_close_dialog).readonly(),
            // @api.readonly
            Method::new("action_open_document", mail_activity_actions::action_open_document).readonly(),
            Method::new("action_reschedule_today", mail_activity_actions::action_reschedule_today),
            Method::new("action_reschedule_tomorrow", mail_activity_actions::action_reschedule_tomorrow),
            Method::new("action_reschedule_nextweek", mail_activity_actions::action_reschedule_nextweek),
            Method::new("action_reschedule_customdate", mail_activity_actions::action_reschedule_customdate),
            Method::new("_store_activity_fields", mail_activity_actions::_store_activity_fields),
            // @api.readonly + @api.model
            Method::new("get_activity_data", mail_activity_actions::get_activity_data).model().readonly(),
            Method::new("_classify_by_model", _classify_by_model),
            // @api.autovacuum
            Method::new("_gc_delete_old_overdue_activities", _gc_delete_old_overdue_activities)
                .autovacuum(true),
            Method::new("_get_activity_done_message_extra_values", _get_activity_done_message_extra_values),
        ]
    }
}

/// One `res_access_<operation>` field
/// (mail_activity.py:77-96): `groups=fields.NO_ACCESS` (`'.'`), the
/// lambda-bound compute / search as named methods, `compute_sudo=True` and
/// `depends_context=('uid',)`.
fn res_access_field(operation: &'static str) -> FieldDef {
    FieldDef::boolean(&format!("res_access_{operation}"))
        .groups(".")
        .compute(match operation {
            "read" => "_compute_res_access_read",
            "write" => "_compute_res_access_write",
            "create" => "_compute_res_access_create",
            _ => "_compute_res_access_unlink",
        })
        .search(match operation {
            "read" => "_search_res_access_read",
            "write" => "_search_res_access_write",
            "create" => "_search_res_access_create",
            _ => "_search_res_access_unlink",
        })
        .compute_sudo(true)
        .depends_context(&["uid"])
}

method! {
    /// `_default_activity_type(self)` (mail_activity.py:47), `@api.model`.
    pub async fn _default_activity_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // default_vals = self.default_get(['res_model_id', 'res_model'])
        let ret = recs
            .call("default_get", &[v!(["res_model_id", "res_model"])], &Object::new())
            .await?;
        let default_vals = super::ret_value(ret, "default_get")?;
        // current_model = default_vals.get('res_model')
        let mut current_model = default_vals.get("res_model").cloned().unwrap_or(Value::Null);
        if default_vals.get("res_model_id").is_some_and(Value::is_truthy) {
            let Some(res_model_id) = default_vals.get("res_model_id").and_then(Value::as_i64) else {
                return Err(OdooError::internal("_default_activity_type: res_model_id is not an id"));
            };
            // current_model = self.env["ir.model"].sudo().browse(default_vals['res_model_id']).model
            current_model = recs.model("ir.model").sudo(true).browse(vec![Id::Db(res_model_id)]).get("model").await?;
        }
        // return self._default_activity_type_for_model(current_model)
        recs.call("_default_activity_type_for_model", &[current_model], &Object::new()).await
    }
}

method! {
    /// `_default_activity_type_for_model(model)` (mail_activity.py:55),
    /// `@api.model`: take first one found, ordered by sequence. Keep it simple.
    pub async fn _default_activity_type_for_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: Value = p.get("model", Value::Null)?;
        p.done()?;
        let activity_type = if model.is_truthy() {
            recs
                .model("mail.activity.type")
                .search(
                    &v!(["|", v!(["res_model", "=", model]), v!(["res_model", "=", false])]),
                    0,
                    Some(1),
                    None,
                )
                .await?
        } else {
            recs
                .model("mail.activity.type")
                .search(&v!([v!(["res_model", "=", false])]), 0, Some(1), None)
                .await?
        };
        Ok(Ret::Records(activity_type))
    }
}

method! {
    /// `_compute_state_from_date(date_deadline, tz=False)` (mail_activity.py:238),
    /// `@api.model`.
    pub async fn _compute_state_from_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date_deadline: Value = p.get("date_deadline", Value::Null)?;
        let tz: Value = p.get("tz", v!(false))?;
        p.done()?;
        Ok(Ret::Value(compute_state_from_date(recs, &date_deadline, &tz).await?))
    }
}

/// The body of `_compute_state_from_date` (mail_activity.py:238): the state
/// string for a deadline, given the timezone of the activity's assignee.
pub(crate) async fn compute_state_from_date(recs: &Records, date_deadline: &Value, tz: &Value) -> OdooResult<Value> {
    use odoo_orm::fields_temporal;
    // date_deadline = fields.Date.to_date(date_deadline) — a falsy value
    // would crash `date_deadline - today` in Python; the port raises the same
    // internal error
    let Some(date_deadline) = fields_temporal::date_to_date(date_deadline)? else {
        return Err(OdooError::internal(format!(
            "unsupported operand type(s) for -: '{date_deadline}' and 'datetime.date'",
        )));
    };
    let today = if tz.is_truthy() {
        let Some(tz) = tz.as_str() else {
            return Err(OdooError::internal("_compute_state_from_date: tz is not a string"));
        };
        // today = fields.Date.context_today(self.with_context(tz=tz))
        fields_temporal::date_context_today(&recs.with_context(vals! {"tz": tz}), None).await?
    } else {
        // today = fields.Date.context_today(self)
        fields_temporal::date_context_today(recs, None).await?
    };
    let diff = date_deadline - today;
    Ok(Value::from(if diff.num_days() == 0 {
        "today"
    } else if diff.num_days() < 0 {
        "overdue"
    } else {
        "planned"
    }))
}

method! {
    /// `_get_todo_activities_by_user(timestamp=None)` (mail_activity.py:336):
    /// return active and due activities per responsible, in their own
    /// timezone.
    pub async fn _get_todo_activities_by_user(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let timestamp: Option<Value> = p.opt("timestamp")?;
        p.done()?;
        let todo_activities_by_user = todo_activities_by_user(recs, timestamp.as_ref()).await?;
        // The registered form: a list of `[user as [model, [ids]], activities
        // as [model, [ids]]]` pairs (a `Value` cannot hold recordsets,
        // contract §14).
        let rows = todo_activities_by_user
            .into_iter()
            .map(|(user, user_activities)| {
                v!([super::value_of_records(&user), super::value_of_records(&user_activities)])
            })
            .collect::<Vec<_>>();
        Ok(Ret::Value(Value::from_vec(rows)))
    }
}

/// The body of `_get_todo_activities_by_user` (mail_activity.py:336), typed
/// for the callers of this file (Python keys the dict by the user recordset).
pub(crate) async fn todo_activities_by_user(
    recs: &Records,
    timestamp: Option<&Value>,
) -> OdooResult<Vec<(Records, Records)>> {
    use odoo_orm::fields_temporal;
    // timestamp = fields.Datetime.now() if timestamp is None else timestamp
    let timestamp = match timestamp {
        Some(timestamp) => timestamp.clone(),
        None => Value::Datetime(fields_temporal::datetime_now()),
    };
    let Some(timestamp) = timestamp.as_datetime() else {
        return Err(OdooError::internal("_get_todo_activities_by_user: timestamp is not a datetime"));
    };
    let mut todo_activities_by_user: Vec<(Records, Records)> = Vec::new();
    for (_key, (user_value, user_recs)) in recs.grouped_field("user_id").await? {
        // if not user: continue
        if !user_value.is_truthy() || user_recs.is_empty() {
            continue;
        }
        // today = fields.Date.context_today(self.with_context(tz=user.tz or 'UTC'), timestamp=timestamp)
        let tz = user_recs.get("tz").await?;
        let tz = tz.as_str().filter(|tz| !tz.is_empty()).unwrap_or("UTC");
        let today = fields_temporal::date_context_today(&recs.with_context(vals! {"tz": tz}), Some(timestamp)).await?;
        let user_activities = user_recs
            .filtered(|activity| {
                let today = today;
                Box::pin(async move {
                    let active = activity.get("active").await?;
                    let date_deadline = activity.get("date_deadline").await?;
                    Ok(active.is_truthy()
                        && date_deadline
                            .py_cmp(&Value::from(today))
                            .is_some_and(|ord| ord != std::cmp::Ordering::Greater))
                })
            })
            .await?;
        todo_activities_by_user.push((user_recs, user_activities));
    }
    Ok(todo_activities_by_user)
}

/// One entry of `_classify_by_model` (mail_activity.py:1043): the activities
/// of one model and the ids of their records.
#[derive(Clone)]
pub(crate) struct ClassifiedByModel {
    /// `activity_data['activities']`: the activities of that model.
    pub activities: Records,
    /// `activity_data['record_ids']`: the ids of the linked records, in the
    /// same order.
    pub record_ids: Vec<i64>,
}

method! {
    /// `_classify_by_model(self)` (mail_activity.py:1043): to ease batch
    /// computation of various activities related methods they are classified
    /// by model. Activities not linked to a valid record through res_model /
    /// res_id are ignored.
    ///
    /// :returns: for each model having at least one activity in self, have a
    ///     sub-dict containing `activities` (activities related to that
    ///     model) and `record_ids` (record linked to the activities of that
    ///     model, in same order).
    ///
    /// The registered form: `{model: {"activities": [model, [ids]],
    /// "record_ids": [ids]}}` (the activities recordset travels as
    /// `[model, [ids]]`, contract §14).
    pub async fn _classify_by_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let data_by_model = classify_by_model(recs).await?;
        let mut result = odoo::value::Object::new();
        for (model, data) in &data_by_model {
            result.insert(
                model.clone(),
                v!({
                    "activities": super::value_of_records(&data.activities),
                    "record_ids": Value::from_vec(data.record_ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>()),
                }),
            );
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// The body of `_classify_by_model` (mail_activity.py:1043), typed for the
/// callers of this file (Python keys the dict by the model name, in
/// first-seen order).
pub(crate) async fn classify_by_model(recs: &Records) -> OdooResult<Vec<(String, ClassifiedByModel)>> {
    let mut data_by_model: Vec<(String, ClassifiedByModel)> = Vec::new();
    for activity in recs.iter() {
        // if activity.res_model and activity.res_id
        let res_model = activity.get("res_model").await?;
        let res_id = activity.get("res_id").await?;
        if !res_model.is_truthy() || !res_id.is_truthy() {
            continue;
        }
        let Some(model) = res_model.as_str() else {
            return Err(OdooError::internal("_classify_by_model: res_model is not a string"));
        };
        let res_id = res_id
            .as_i64()
            .ok_or_else(|| OdooError::internal("_classify_by_model: res_id is not an id"))?;
        let entry = data_by_model.iter_mut().find(|(name, _)| name == model);
        let entry = match entry {
            Some((_, entry)) => entry,
            None => {
                data_by_model.push((
                    model.to_string(),
                    ClassifiedByModel {
                        activities: recs.model("mail.activity"),
                        record_ids: Vec::new(),
                    },
                ));
                let Some((_, entry)) = data_by_model.last_mut() else {
                    unreachable!("pushed above")
                };
                entry
            }
        };
        entry.activities = entry.activities.concat_one(&activity)?;
        entry.record_ids.push(res_id);
    }
    Ok(data_by_model)
}

method! {
    /// `_get_activity_done_message_extra_values(activity)` (mail_activity.py:1087):
    /// to ease passing new values to the mail.message_activity_done chatter
    /// template.
    pub async fn _get_activity_done_message_extra_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let Some(activity) = args.first().map(|value| recs.browse(super::ids_of_value(value))) else {
            return Err(OdooError::internal(
                "_get_activity_done_message_extra_values() missing 1 required positional argument: 'activity'",
            ));
        };
        Ok(Ret::Value(get_activity_done_message_extra_values(recs, &activity).await?))
    }
}

/// The body of `_get_activity_done_message_extra_values` (mail_activity.py:1087),
/// typed for the callers of this unit.
pub(crate) async fn get_activity_done_message_extra_values(recs: &Records, _activity: &Records) -> OdooResult<Value> {
    let _ = recs;
    Ok(v!({}))
}

method! {
    /// `_gc_delete_old_overdue_activities(self)` (mail_activity.py:1068),
    /// `@api.autovacuum`: delete old overdue activities.
    ///
    /// - If the config_parameter is deleted or 0, the user doesn't want to run this gc routine
    /// - If the config_parameter is set to a negative number, it's an invalid value, we skip the gc routine
    /// - If the config_parameter is set to a positive number, we delete only overdue activities which deadline is older than X years
    pub async fn _gc_delete_old_overdue_activities(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // year_threshold = self.env['ir.config_parameter'].sudo().get_int('mail.activity.gc.delete_overdue_years')
        let ret = recs
            .model("ir.config_parameter")
            .sudo(true)
            .call("get_int", &[v!("mail.activity.gc.delete_overdue_years")], &Object::new())
            .await?;
        let year_threshold = super::ret_value(ret, "ir.config_parameter.get_int")?;
        let Some(year_threshold) = year_threshold.to_i64() else {
            return Err(OdooError::internal("_gc_delete_old_overdue_activities: get_int did not return an int"));
        };
        if year_threshold == 0 {
            _logger().warning(
                "The ir.config_parameter 'mail.activity.gc.delete_overdue_years' is missing or set to 0. Skipping gc routine.",
            );
            return Ok(Ret::None);
        }
        if year_threshold < 0 {
            _logger().warning(
                "The ir.config_parameter 'mail.activity.gc.delete_overdue_years' is set to a negative number which is invalid. Skipping gc routine.",
            );
            return Ok(Ret::None);
        }
        // deadline_threshold_dt = datetime.now() - relativedelta(years=year_threshold)
        let deadline_threshold_dt =
            chrono::Local::now().naive_local() - odoo_tools::date_utils::RelativeDelta::years(year_threshold);
        // old_overdue_activities = self.env['mail.activity'].search(
        //     [('date_deadline', '<', deadline_threshold_dt)], limit=10_000)
        let old_overdue_activities = recs
            .model("mail.activity")
            .search(
                &v!([v!(["date_deadline", "<", Value::Datetime(deadline_threshold_dt)])]),
                0,
                Some(10_000),
                None,
            )
            .await?;
        old_overdue_activities.unlink().await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::{DomainSpec, FieldArgs, MethodSpec, SelectionSpec};

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = MailActivity;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.activity"));
        assert_eq!(meta.description.as_deref(), Some("Activity"));
        assert_eq!(meta.order.as_deref(), Some("date_deadline ASC, id ASC"));
        assert_eq!(meta.rec_name.as_deref(), Some("summary"));
        // the two `models.Constraint` of the class, in declaration order
        assert_eq!(meta.sql_constraints.len(), 2);
        assert_eq!(meta.sql_constraints[0].name, "_check_res_id_is_set_if_model");
        assert_eq!(
            meta.sql_constraints[0].message,
            "Activities have to be linked to records with a not null res_id."
        );
        assert_eq!(meta.sql_constraints[1].name, "_check_user_id_is_set_if_model");
        assert_eq!(
            meta.sql_constraints[1].message,
            "Activities must be assigned if not attached to a document."
        );
        // `_unassigned_role_idx = models.Index(...)`
        assert_eq!(meta.indexes.len(), 1);
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailActivity.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "res_model_id",
                "res_model",
                "res_model_name",
                "res_id",
                "res_name",
                "res_access_read",
                "res_access_write",
                "res_access_create",
                "res_access_unlink",
                "activity_type_id",
                "activity_category",
                "activity_decoration",
                "icon",
                "activity_plan_id",
                "activity_template_id",
                "phone",
                "summary",
                "note",
                "date_deadline",
                "date_done",
                "feedback",
                "automated",
                "technical_usage",
                "attachment_ids",
                "user_id",
                "role_id",
                "user_tz",
                "state",
                "mail_template_ids",
                "can_write",
                "active",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // res_model: related, precompute, stored, readonly
        let res_model = field("res_model");
        assert_eq!(res_model.related.as_deref(), Some("res_model_id.model"));
        assert_eq!(res_model.precompute, Some(true));
        assert_eq!(res_model.store, Some(true));
        assert_eq!(res_model.readonly, Some(true));
        // res_id: Many2oneReference(model_field='res_model')
        let res_id = field("res_id");
        assert_eq!(res_id.ty, odoo_orm::fields::FieldType::Many2oneReference);
        assert_eq!(res_id.index, Some(IndexSpec::BTree));
        // res_access_read: groups '.', compute_sudo, depends_context uid
        let res_access_read = field("res_access_read");
        assert!(matches!(&res_access_read.groups, Some(odoo_orm::fields::GroupsSpec::XmlIds(xmlids)) if xmlids == "."));
        assert_eq!(res_access_read.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_res_access_read"));
        assert_eq!(res_access_read.search.as_ref().and_then(|s| s.as_name()), Some("_search_res_access_read"));
        assert_eq!(res_access_read.compute_sudo, Some(true));
        assert_eq!(res_access_read.depends_context.as_deref(), Some(["uid".to_string()].as_slice()));
        // activity_type_id: string domain, restrict, btree_not_null, default
        let activity_type_id = field("activity_type_id");
        assert_eq!(activity_type_id.comodel(), Some("mail.activity.type"));
        assert_eq!(activity_type_id.index, Some(IndexSpec::BTreeNotNull));
        let FieldArgs::Many2one { domain: DomainSpec::Expr(expr), ondelete, .. } = &activity_type_id.args else {
            panic!("activity_type_id is a Many2one with an Expr domain");
        };
        assert_eq!(expr, "['|', ('res_model', '=', False), ('res_model', '=', res_model)]");
        assert_eq!(ondelete.as_deref(), Some("restrict"));
        assert_eq!(activity_type_id.default.as_ref().and_then(|d| d.as_name()), Some("_default_activity_type"));
        // attachment_ids: the explicit relation
        let attachment_ids = field("attachment_ids");
        assert_eq!(attachment_ids.comodel(), Some("ir.attachment"));
        let FieldArgs::Many2many { relation, column1, column2, .. } = &attachment_ids.args else {
            panic!("attachment_ids is a Many2many");
        };
        assert_eq!(relation.as_deref(), Some("activity_attachment_rel"));
        assert_eq!(column1.as_deref(), Some("activity_id"));
        assert_eq!(column2.as_deref(), Some("attachment_id"));
        // user_id: static domain from the lambda
        let user_id = field("user_id");
        let FieldArgs::Many2one { domain: DomainSpec::Static(domain), .. } = &user_id.args else {
            panic!("user_id is a Many2one with a Static domain");
        };
        assert_eq!(domain, &v!([v!(["share", "=", false]), v!(["role", "!=", "light_user"])]));
        // state: the four selection values
        let state = field("state");
        let FieldArgs::Selection { selection: Some(SelectionSpec::Static(pairs)), .. } = &state.args else {
            panic!("state is a Selection");
        };
        assert_eq!(
            pairs,
            &[
                ("overdue".to_string(), "Overdue".to_string()),
                ("today".to_string(), "Today".to_string()),
                ("planned".to_string(), "Planned".to_string()),
                ("done".to_string(), "Done".to_string()),
            ]
        );
        // technical_usage
        let technical_usage = field("technical_usage");
        let FieldArgs::Selection { selection: Some(SelectionSpec::Static(pairs)), .. } = &technical_usage.args else {
            panic!("technical_usage is a Selection");
        };
        assert_eq!(pairs, &[("none".to_string(), "Non Technical".to_string())]);
        assert!(matches!(&technical_usage.default, Some(MethodSpec::Static(value)) if value == &v!("none")));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailActivity.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "default_get",
                "_default_activity_type",
                "_default_activity_type_for_model",
                "_compute_date_done",
                "_compute_res_name",
                "_compute_state",
                "_compute_phone",
                "_get_phone_numbers_by_activity",
                "_get_phone_number_from_record",
                "_compute_state_from_date",
                "_compute_can_write",
                "_compute_date_deadline",
                "_compute_note",
                "_compute_summary",
                "_compute_user_id",
                "_compute_role_id",
                "_compute_res_access",
                "_compute_res_access_read",
                "_compute_res_access_write",
                "_compute_res_access_create",
                "_compute_res_access_unlink",
                "_make_access_error_message",
                "_get_todo_activities_by_user",
                "create",
                "write",
                "unlink",
                "_search",
                "_search_res_access",
                "_search_res_access_read",
                "_search_res_access_write",
                "_search_res_access_create",
                "_search_res_access_unlink",
                "_compute_display_name",
                "action_notify",
                "action_done",
                "action_done_redirect_to_other",
                "action_feedback",
                "action_done_schedule_next",
                "action_feedback_schedule_next",
                "_action_done",
                "action_close_dialog",
                "action_open_document",
                "action_reschedule_today",
                "action_reschedule_tomorrow",
                "action_reschedule_nextweek",
                "action_reschedule_customdate",
                "_store_activity_fields",
                "get_activity_data",
                "_classify_by_model",
                "_gc_delete_old_overdue_activities",
                "_get_activity_done_message_extra_values",
            ]
        );
        let method = |name: &str| methods.iter().find(|m| m.name == name).unwrap();
        // @api.model
        assert!(method("default_get").flags.model);
        assert!(method("_compute_state_from_date").flags.model);
        // @api.model_create_multi
        assert!(method("create").flags.create_multi);
        // @api.readonly
        assert!(method("action_close_dialog").flags.readonly);
        assert!(method("get_activity_data").flags.model && method("get_activity_data").flags.readonly);
        // @api.autovacuum
        assert!(method("_gc_delete_old_overdue_activities").flags.autovacuum);
        // @api.depends(...)
        assert_eq!(method("_compute_date_done").flags.depends, vec!["active"]);
        assert_eq!(method("_compute_state").flags.depends, vec!["active", "date_deadline"]);
        assert_eq!(method("_compute_display_name").flags.depends, vec!["summary", "activity_type_id"]);
    }

    /// `ALLOW_SUDO_SEARCH_FIELDS` covers exactly the fields declared with
    /// `allow_sudo_search=True` (mail_activity.py:62-150).
    #[test]
    fn test_allow_sudo_search_fields() {
        assert_eq!(ALLOW_SUDO_SEARCH_FIELDS.len(), 13);
        assert!(ALLOW_SUDO_SEARCH_FIELDS.contains(&"res_model_id"));
        assert!(ALLOW_SUDO_SEARCH_FIELDS.contains(&"date_deadline"));
        assert!(!ALLOW_SUDO_SEARCH_FIELDS.contains(&"summary"));
        assert!(!ALLOW_SUDO_SEARCH_FIELDS.contains(&"feedback"));
    }

    /// `SECURITY_FIELDS` (mail_activity.py:21).
    #[test]
    fn test_security_fields() {
        assert_eq!(SECURITY_FIELDS, ["res_model", "res_id", "user_id"]);
    }
}
