//! Port of `odoo/addons/mail/models: mail_activity_mixin.py (537),
//! mail_activity_plan.py (58), mail_activity_plan_template.py (191),
//! mail_activity_type.py (176), mail_alias.py (534)` (unit
//! mail-mdl-mail_activity_mixin).
//!
//! Five Python files, five classes:
//! - `MailActivityMixin` (`mail_activity_mixin.py:15`): the
//!   `mail.activity.mixin` abstract mixin adding the activities management on
//!   a model — ported in this file (fields, registration) and [`mixin`]
//!   (method bodies);
//! - `MailActivityPlan` (`mail_activity_plan.py:6`, `mail.activity.plan`) —
//!   [`plan::MailActivityPlan`];
//! - `MailActivityPlanTemplate` (`mail_activity_plan_template.py:10`,
//!   `mail.activity.plan.template`) — [`plan_template::MailActivityPlanTemplate`];
//! - `MailActivityType` (`mail_activity_type.py:10`, `mail.activity.type`) —
//!   [`activity_type::MailActivityType`];
//! - `MailAlias` (`mail_alias.py:19`, `mail.alias`) — [`alias::MailAlias`].
//!
//! The submodules carry explicit `#[path]` attributes: the unit crate includes
//! this file through a `#[path]` on `mod mail_activity_mixin`, which makes
//! implicit submodule resolution look next to the including file instead of
//! next to this one. With the explicit paths both the unit crate and the real
//! crate (`src/models.rs` doing a plain `pub mod mail_activity_mixin;`)
//! resolve the same files.

#[path = "mail_activity_mixin/alias.rs"]
pub mod alias;
#[path = "mail_activity_mixin/mail_activity_type.rs"]
pub mod activity_type;
#[path = "mail_activity_mixin/mixin.rs"]
pub mod mixin;
#[path = "mail_activity_mixin/mail_activity_plan.rs"]
pub mod plan;
#[path = "mail_activity_mixin/mail_activity_plan_template.rs"]
pub mod plan_template;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

// ---------------------------------------------------------------------------
// Helpers shared by the submodules: the dynamic-call plumbing (a recordset
// travels through a dynamic call as ids, contract §13).
// ---------------------------------------------------------------------------

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(super) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// The `Value` a dynamic call returned, when it must carry one.
pub(super) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset a `Ret` is known to carry (`Ret::None` reads as the empty
/// recordset of ``model``, like a falsy Python recordset).
pub(super) fn ret_records(ret: Ret, model: &Records, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(model.browse(())),
        Ret::Value(_) => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value).
pub(super) fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, like a falsy Python recordset).
pub(super) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(db_id(id)?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The id of a many2one target as the `Value` a `set`/vals dict carries
/// (`False` for an empty recordset, like `record.id` in Python).
pub(super) fn id_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
    }
}

/// The ids of a recordset as the list of int `Value`s a domain leaf or an SQL
/// parameter carries.
pub(super) fn ids_value_list(recs: &Records) -> OdooResult<Vec<Value>> {
    Ok(recs.int_ids()?.into_iter().map(Value::Int).collect())
}

/// The legacy domain value of a [`odoo_orm::domains::Domain`]: the shape a
/// search method returns through a dynamic call (`Domain.iter_legacy()`).
pub(super) fn domain_value(domain: &odoo_orm::domains::Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

/// `value or False`: the falsy forms normalized to `False` (Python evaluates
/// ``a or False`` before comparisons).
pub(super) fn or_false(value: &Value) -> Value {
    if value.is_truthy() {
        value.clone()
    } else {
        Value::Bool(false)
    }
}

// ---------------------------------------------------------------------------
// `MailActivityMixin` (mail_activity_mixin.py:15).
// ---------------------------------------------------------------------------

/// `class MailActivityMixin(models.AbstractModel)` (mail_activity_mixin.py:15):
/// a mixin class to use if you want to add activities management on a model.
/// It works like the mail.thread mixin. It defines an `activity_ids` one2many
/// field toward activities using `res_id` and `res_model_id`. Various related
/// / computed fields are also added to have a global status of activities on
/// documents.
///
/// Some context keys allow to control the mixin behavior:
///
/// * ``mail_activity_automation_skip``: skip activities automation; it means
///   no automated activities will be generated, updated or unlinked, allowing
///   to save computation and avoid generating unwanted activities;
pub struct MailActivityMixin;

impl ModelDef for MailActivityMixin {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.activity.mixin") // _name
            .description("Activity Mixin")     // _description
            .abstract_()                       // models.AbstractModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::one2many("activity_ids", "mail.activity", "res_id")
                .string("Activities")
                .bypass_search_access(true)
                .groups("base.group_user"),
            FieldDef::selection(
                "activity_state",
                SelectionSpec::Static(vec![
                    ("overdue".into(), "Overdue".into()),
                    ("today".into(), "Today".into()),
                    ("planned".into(), "Planned".into()),
                ]),
            )
            .string("Activity State")
            .compute("_compute_activity_state")
            .compute_sql("_compute_sql_activity_state")
            .compute_sudo(false)
            .groups("base.group_user")
            .help(
                "Status based on activities\nOverdue: Due date is already passed\n\
                 Today: Activity date is today\nPlanned: Future activities.",
            ),
            FieldDef::many2one("activity_user_id", "res.users")
                .string("Responsible User")
                .compute("_compute_activity_user_id")
                .readonly(true)
                .search("_search_activity_user_id")
                .groups("base.group_user"),
            FieldDef::many2one("activity_type_id", "mail.activity.type")
                .string("Next Activity Type")
                .related("activity_ids.activity_type_id")
                .readonly(false)
                .search("_search_activity_type_id")
                .groups("base.group_user"),
            FieldDef::char("activity_type_icon")
                .string("Activity Type Icon")
                .related("activity_ids.icon"),
            FieldDef::date("activity_date_deadline")
                .string("Next Activity Deadline")
                .compute("_compute_activity_date_deadline")
                .search("_search_activity_date_deadline")
                .compute_sudo(false)
                .readonly(true)
                .store(false)
                .groups("base.group_user"),
            FieldDef::date("my_activity_date_deadline")
                .string("My Activity Deadline")
                .compute("_compute_my_activity_date_deadline")
                .search("_search_my_activity_date_deadline")
                .compute_sudo(false)
                .readonly(true)
                .groups("base.group_user"),
            FieldDef::char("activity_summary")
                .string("Next Activity Summary")
                .related("activity_ids.summary")
                .readonly(false)
                .search("_search_activity_summary")
                .groups("base.group_user"),
            FieldDef::selection(
                "activity_exception_decoration",
                SelectionSpec::Static(vec![
                    ("warning".into(), "Alert".into()),
                    ("danger".into(), "Error".into()),
                ]),
            )
            .compute("_compute_activity_exception_type")
            .search("_search_activity_exception_decoration")
            .help("Type of the exception activity on record."),
            FieldDef::char("activity_exception_icon")
                .string("Icon")
                .help("Icon to indicate an exception activity.")
                .compute("_compute_activity_exception_type"),
            FieldDef::many2many("activity_plans_ids", "mail.activity.plan", "", "", "")
                .string("Activity Plans")
                .compute("_compute_activity_plans_ids")
                .search("_search_activity_plans_ids"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_default_activity_type", mixin::_default_activity_type),
            // @api.depends('activity_ids')
            Method::new("_compute_activity_plans_ids", mixin::_compute_activity_plans_ids)
                .depends(&["activity_ids"]),
            Method::new("_search_activity_plans_ids", mixin::_search_activity_plans_ids),
            // @api.depends('activity_ids.activity_type_id.decoration_type',
            //              'activity_ids.activity_type_id.icon')
            Method::new("_compute_activity_exception_type", mixin::_compute_activity_exception_type).depends(&[
                "activity_ids.activity_type_id.decoration_type",
                "activity_ids.activity_type_id.icon",
            ]),
            // @api.depends('activity_ids.user_id')
            Method::new("_compute_activity_user_id", mixin::_compute_activity_user_id)
                .depends(&["activity_ids.user_id"]),
            Method::new(
                "_search_activity_exception_decoration",
                mixin::_search_activity_exception_decoration,
            ),
            // @api.depends('activity_ids.state')
            Method::new("_compute_activity_state", mixin::_compute_activity_state).depends(&["activity_ids.state"]),
            Method::new("_compute_sql_activity_state", mixin::_compute_sql_activity_state),
            // @api.depends('activity_ids.date_deadline')
            Method::new("_compute_activity_date_deadline", mixin::_compute_activity_date_deadline)
                .depends(&["activity_ids.date_deadline"]),
            Method::new("_search_activity_date_deadline", mixin::_search_activity_date_deadline),
            // @api.model
            Method::new("_search_activity_user_id", mixin::_search_activity_user_id).model(),
            // @api.model
            Method::new("_search_activity_type_id", mixin::_search_activity_type_id).model(),
            // @api.model
            Method::new("_search_activity_summary", mixin::_search_activity_summary).model(),
            // @api.depends('activity_ids.date_deadline', 'activity_ids.user_id')
            // @api.depends_context('uid')
            Method::new("_compute_my_activity_date_deadline", mixin::_compute_my_activity_date_deadline)
                .depends(&["activity_ids.date_deadline", "activity_ids.user_id"])
                .depends_context(&["uid"]),
            Method::new("_search_my_activity_date_deadline", mixin::_search_my_activity_date_deadline),
            Method::new("write", mixin::write),
            // Reschedules next my activity to Today
            Method::new("action_reschedule_my_next_today", mixin::action_reschedule_my_next_today),
            // Reschedules next my activity to Tomorrow
            Method::new("action_reschedule_my_next_tomorrow", mixin::action_reschedule_my_next_tomorrow),
            // Reschedules next my activity to Next Monday
            Method::new("action_reschedule_my_next_nextweek", mixin::action_reschedule_my_next_nextweek),
            // Reschedules next my activity to specified date.
            Method::new("action_reschedule_my_next_customdate", mixin::action_reschedule_my_next_customdate),
            Method::new("activity_send_mail", mixin::activity_send_mail),
            Method::new("activity_search", mixin::activity_search),
            Method::new("_activity_schedule_create_vals", mixin::_activity_schedule_create_vals),
            Method::new("activity_schedule", mixin::activity_schedule),
            Method::new("_activity_schedule_postprocess", mixin::_activity_schedule_postprocess),
            Method::new("_activity_schedule_with_view", mixin::_activity_schedule_with_view),
            Method::new("activity_reschedule", mixin::activity_reschedule),
            Method::new("activity_feedback", mixin::activity_feedback),
            Method::new("activity_unlink", mixin::activity_unlink),
        ]
    }
}

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(MailActivityMixin),
        Arc::new(plan::MailActivityPlan),
        Arc::new(plan_template::MailActivityPlanTemplate),
        Arc::new(activity_type::MailActivityType),
        Arc::new(alias::MailAlias),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_describes_the_python_classes() {
        let mixin = MailActivityMixin;
        assert_eq!(mixin.module(), "mail");
        let meta = mixin.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.activity.mixin"));
        assert_eq!(meta.description.as_deref(), Some("Activity Mixin"));
        assert!(meta.abstract_);

        let plan = plan::MailActivityPlan.meta();
        assert_eq!(plan.name.as_deref(), Some("mail.activity.plan"));
        assert_eq!(plan.description.as_deref(), Some("Activity Plan"));
        assert_eq!(plan.order.as_deref(), Some("id DESC"));
        assert!(!plan.abstract_);

        let template = plan_template::MailActivityPlanTemplate.meta();
        assert_eq!(template.name.as_deref(), Some("mail.activity.plan.template"));
        assert_eq!(template.description.as_deref(), Some("Activity plan template"));
        assert_eq!(template.order.as_deref(), Some("sequence, id"));
        assert_eq!(template.rec_name.as_deref(), Some("summary"));

        let activity_type = activity_type::MailActivityType.meta();
        assert_eq!(activity_type.name.as_deref(), Some("mail.activity.type"));
        assert_eq!(activity_type.description.as_deref(), Some("Activity Type"));
        assert_eq!(activity_type.order.as_deref(), Some("sequence, id"));
        assert_eq!(activity_type.rec_name.as_deref(), Some("name"));

        let alias = alias::MailAlias.meta();
        assert_eq!(alias.name.as_deref(), Some("mail.alias"));
        assert_eq!(alias.description.as_deref(), Some("Email Alias"));
        assert_eq!(alias.order.as_deref(), Some("alias_model_id, alias_name"));
        assert_eq!(alias.rec_name.as_deref(), Some("alias_name"));
        assert_eq!(alias.rec_names_search.as_deref(), Some(&["alias_name".to_string(), "alias_domain".to_string()][..]));
    }

    #[test]
    fn test_mixin_fields_match_the_python_definitions() {
        let fields = MailActivityMixin.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "activity_ids",
                "activity_state",
                "activity_user_id",
                "activity_type_id",
                "activity_type_icon",
                "activity_date_deadline",
                "my_activity_date_deadline",
                "activity_summary",
                "activity_exception_decoration",
                "activity_exception_icon",
                "activity_plans_ids",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // activity_ids: one2many(mail.activity, res_id), bypass_search_access
        let activity_ids = field("activity_ids");
        assert_eq!(activity_ids.comodel(), Some("mail.activity"));
        let odoo_orm::fields::FieldArgs::One2many { bypass_search_access, .. } = &activity_ids.args
        else {
            panic!("activity_ids is a one2many");
        };
        assert_eq!(*bypass_search_access, Some(true));
        let xml_ids = |f: &FieldDef| -> String {
            match &f.groups {
                Some(odoo_orm::fields::GroupsSpec::XmlIds(xml_ids)) => xml_ids.clone(),
                _ => String::new(),
            }
        };
        assert_eq!(xml_ids(activity_ids), "base.group_user");
        // activity_state: compute + compute_sql + explicit compute_sudo=False
        let state = field("activity_state");
        assert_eq!(state.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_activity_state"));
        assert!(state.has_compute_sql());
        assert_eq!(state.compute_sudo, Some(false));
        // activity_type_id: related, writable through the related, searchable
        let type_id = field("activity_type_id");
        assert_eq!(type_id.related.as_deref(), Some("activity_ids.activity_type_id"));
        assert_eq!(type_id.readonly, Some(false));
        assert_eq!(type_id.search.as_ref().and_then(|s| s.as_name()), Some("_search_activity_type_id"));
        // activity_date_deadline: store=False compute_sudo=False
        let deadline = field("activity_date_deadline");
        assert_eq!(deadline.store, Some(false));
        assert_eq!(deadline.compute_sudo, Some(false));
        assert_eq!(deadline.readonly, Some(true));
        // activity_plans_ids: many2many(mail.activity.plan)
        let plans_ids = field("activity_plans_ids");
        assert_eq!(plans_ids.comodel(), Some("mail.activity.plan"));
    }

    #[test]
    fn test_mixin_methods_match_the_python_definitions() {
        let methods = MailActivityMixin.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_default_activity_type",
                "_compute_activity_plans_ids",
                "_search_activity_plans_ids",
                "_compute_activity_exception_type",
                "_compute_activity_user_id",
                "_search_activity_exception_decoration",
                "_compute_activity_state",
                "_compute_sql_activity_state",
                "_compute_activity_date_deadline",
                "_search_activity_date_deadline",
                "_search_activity_user_id",
                "_search_activity_type_id",
                "_search_activity_summary",
                "_compute_my_activity_date_deadline",
                "_search_my_activity_date_deadline",
                "write",
                "action_reschedule_my_next_today",
                "action_reschedule_my_next_tomorrow",
                "action_reschedule_my_next_nextweek",
                "action_reschedule_my_next_customdate",
                "activity_send_mail",
                "activity_search",
                "_activity_schedule_create_vals",
                "activity_schedule",
                "_activity_schedule_postprocess",
                "_activity_schedule_with_view",
                "activity_reschedule",
                "activity_feedback",
                "activity_unlink",
            ]
        );
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        // @api.model on the three search helpers
        assert!(flags_of("_search_activity_user_id").model);
        assert!(flags_of("_search_activity_type_id").model);
        assert!(flags_of("_search_activity_summary").model);
        // @api.depends_context('uid') on my_activity_date_deadline
        let my_deadline = flags_of("_compute_my_activity_date_deadline");
        assert_eq!(my_deadline.depends, vec!["activity_ids.date_deadline", "activity_ids.user_id"]);
        assert_eq!(my_deadline.depends_context, vec!["uid"]);
        // @api.depends('activity_ids') on activity_plans_ids
        assert_eq!(flags_of("_compute_activity_plans_ids").depends, vec!["activity_ids"]);
    }

    #[test]
    fn test_defs_lists_the_classes_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                Some("mail.activity.mixin".to_string()),
                Some("mail.activity.plan".to_string()),
                Some("mail.activity.plan.template".to_string()),
                Some("mail.activity.type".to_string()),
                Some("mail.alias".to_string()),
            ]
        );
    }

    /// An empty `mail.activity.mixin` recordset over a bare registry (for the
    /// search methods, which only read the environment).
    fn test_mixin_recs() -> Records {
        use odoo_orm::environments::Environment;
        use odoo_orm::model_class::ModelClass;
        use odoo_orm::registry::Registry;

        let mut registry = Registry::init("mail_activity_mixin_entry", Vec::new());
        let mut class = ModelClass::new("mail.activity.mixin", MailActivityMixin.meta());
        class.fields.insert(
            "activity_ids".into(),
            {
                let name = "activity_ids".to_string();
                let mut f = FieldDef::one2many("activity_ids", "mail.activity", "res_id");
                f.setup_attrs("mail.activity.mixin", &name);
                f
            },
        );
        registry.set_model("mail.activity.mixin", Arc::new(class));
        Environment::null_cursor(Arc::new(registry)).model("mail.activity.mixin")
    }

    /// The `MethodFn` of a registered method of the mixin.
    fn mixin_fn(name: &str) -> odoo_orm::method::MethodFn {
        MailActivityMixin
            .methods()
            .into_iter()
            .find(|m| m.name == name)
            .unwrap()
            .func
    }

    #[tokio::test]
    async fn test_search_activity_plans_ids_rewrites_boolean_queries() {
        // `_search_activity_plans_ids('in', [True])` rewrites the boolean-style
        // query into a "has any plan" check (mail_activity_mixin.py:108-132).
        let recs = test_mixin_recs();
        let search = mixin_fn("_search_activity_plans_ids");
        let chain = || {
            Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()))
        };
        let ret = search(
            &recs,
            &[v!("in"), v!([true])],
            &Object::new(),
            &mut odoo_orm::method::MethodCtx::new(chain(), 0),
        )
        .await
        .unwrap();
        assert_eq!(
            ret_value(ret, "_search_activity_plans_ids").unwrap().py_repr(),
            // the legacy list form of Python `[('activity_ids.activity_plan_id', '!=', False)]`
            "[['activity_ids.activity_plan_id', '!=', False]]"
        );
        // `('not in', [False])` is the same "has any plan"
        let ret = search(
            &recs,
            &[v!("not in"), v!([false])],
            &Object::new(),
            &mut odoo_orm::method::MethodCtx::new(chain(), 0),
        )
        .await
        .unwrap();
        assert_eq!(
            ret_value(ret, "_search_activity_plans_ids").unwrap().py_repr(),
            "[['activity_ids.activity_plan_id', '!=', False]]"
        );
    }

    #[tokio::test]
    async fn test_search_activity_user_id_partitions_booleans() {
        // `_search_activity_user_id('in', [True, 42])` keeps the id condition
        // and adds the "has activities" one (mail_activity_mixin.py:228-244).
        let recs = test_mixin_recs();
        let search = mixin_fn("_search_activity_user_id");
        let ret = search(
            &recs,
            &[v!("in"), v!([true, 42])],
            &Object::new(),
            &mut odoo_orm::method::MethodCtx::new(
                Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new())),
                0,
            ),
        )
        .await
        .unwrap();
        let domain = ret_value(ret, "_search_activity_user_id").unwrap();
        // the legacy shape carries the OR and the two branches
        let repr = domain.py_repr();
        assert!(repr.contains("'activity_ids', '!=', False"), "{repr}");
        assert!(repr.contains("'user_id', 'in'"), "{repr}");
    }
}
