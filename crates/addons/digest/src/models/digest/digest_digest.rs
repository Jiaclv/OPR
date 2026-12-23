//! Port of `odoo/addons/digest/models/digest.py` (unit digest-mdl-digest):
//! `class DigestDigest` (`_name = 'digest.digest'`) — the class head (fields,
//! method registration), the small methods and the `Value`-boundary helpers
//! shared with the sibling submodules. The sending flow is [`send`] and the
//! KPI machinery is [`kpi`].
//!
//! Conventions of the port (contract §13/§14): recordsets cross dynamic calls
//! as ids; `_()` is the English string; `_logger` is the `log::` macros.

// Explicit `#[path]` attributes: the unit scratch crate includes this file
// through a `#[path]`, under which the default child-module lookup does not
// use the module's directory (this is also where the real crate resolves
// them).
#[path = "send.rs"]
pub mod send;
#[path = "kpi.rs"]
pub mod kpi;

use std::collections::HashMap;
use std::sync::LazyLock;

use chrono::{NaiveDateTime, Timelike};
use odoo_tools::date_utils::RelativeDelta;

use odoo::prelude::*;
use odoo_orm::fields::SelectionSpec;
// the `method!` macro (exported at the crate root, imported through the
// `method` module's namespace)
use odoo_orm::method;
use odoo_orm::prelude::*;

/// `ODOO_ICONS_CDN_URL` (digest.py:20).
pub const ODOO_ICONS_CDN_URL: &str = "https://download.odoocdn.com/icons";

/// `OVERRIDDEN_ICON_BY_MODULE` (digest.py:21).
pub static OVERRIDDEN_ICON_BY_MODULE: LazyLock<HashMap<&'static str, &'static str>> =
    LazyLock::new(|| HashMap::from([("base", "/base/static/description/settings.png")]));

/// `_logger = logging.getLogger(__name__)` (digest.py:18).
pub const LOGGER_NAME: &str = "odoo.addons.digest.models.digest";

/// The `periodicity` selection table (digest.py:31-34).
pub fn periodicity_selection() -> Vec<(String, String)> {
    vec![
        ("daily".to_string(), "Daily".to_string()),
        ("weekly".to_string(), "Weekly".to_string()),
        ("monthly".to_string(), "Monthly".to_string()),
        ("quarterly".to_string(), "Quarterly".to_string()),
    ]
}

/// The `state` selection table (digest.py:41).
pub fn state_selection() -> Vec<(String, String)> {
    vec![
        ("activated".to_string(), "Activated".to_string()),
        ("deactivated".to_string(), "Deactivated".to_string()),
    ]
}

// ---------------------------------------------------------------------------
// `Value`-boundary helpers shared by the submodules (the conventions of the
// mail addon's units).
// ---------------------------------------------------------------------------

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value).
pub fn ids_of_value(value: &Value) -> Vec<Id> {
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
pub fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(db_id(id)?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The ids of a recordset as the list of int `Value`s a domain leaf or an SQL
/// parameter carries (an empty recordset keeps the empty list, like
/// `record.ids` in Python).
pub fn ids_value_list(recs: &Records) -> OdooResult<Value> {
    Ok(Value::from_vec(recs.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>()))
}

/// The id of a many2one target as the `Value` a `set`/vals dict carries
/// (`False` for an empty recordset, like `record.id` in Python).
pub fn id_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
    }
}

/// The `Value` of a `Ret` known to carry one (`Ret::None` reads as the falsy
/// `False`; a recordset result reads as its ids — a `Records` cannot be stored
/// in a `Value`, contract §14).
pub fn into_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => rec_ids_value(&recs).unwrap_or(Value::Bool(false)),
    }
}

/// The `Value` a dynamic call returned, when it must carry one.
pub fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset a `Ret` is known to carry (`Ret::None` reads as the empty
/// recordset of ``model``, like a falsy Python recordset).
pub fn ret_records(ret: Ret, model: &Records, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(model.browse(())),
        Ret::Value(_) => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// `self.env.user.has_group(...)`: the group check goes through the
/// `res.users` port dynamically.
pub async fn has_group(user: &Records, group_xmlid: &str) -> OdooResult<bool> {
    let has = user.call("has_group", &[Value::from(group_xmlid)], &Object::new()).await?;
    Ok(match has {
        Ret::Value(value) => value.is_truthy(),
        _ => false,
    })
}

/// The `wrong_fields := (kpi_settings_is_cross_company
/// | set(kpi_settings_module.keys())) - set(all_digest_fields)` of
/// `_compute_kpis` (digest.py:305): the override tables naming fields that
/// are not KPI fields of the model. Insertion order kept (the Python set
/// difference order is arbitrary).
pub fn kpi_wrong_fields(is_cross_company: &[String], kpi_module: &Object, all_digest_fields: &[String]) -> Vec<String> {
    let mut wrong: Vec<String> = Vec::new();
    for field_name in is_cross_company.iter().chain(kpi_module.keys()) {
        if !all_digest_fields.iter().any(|name| name == field_name) && !wrong.contains(field_name) {
            wrong.push(field_name.clone());
        }
    }
    wrong
}

// ---------------------------------------------------------------------------
// `DigestDigest` (digest.py:24).
// ---------------------------------------------------------------------------

/// `class DigestDigest(models.Model)` (digest.py:24): the KPI digest.
pub struct DigestDigest;

impl ModelDef for DigestDigest {
    fn module(&self) -> &'static str {
        "digest"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("digest.digest") // _name
            .description("Digest") // _description
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // Digest description
            FieldDef::char("name").string("Name").required(true).translate(true),
            FieldDef::many2many("user_ids", "res.users", "", "", "")
                .string("Recipients")
                .domain("[('share', '=', False)]"),
            FieldDef::selection("periodicity", SelectionSpec::Static(periodicity_selection()))
                .string("Periodicity")
                .default(v!("daily"))
                .required(true),
            FieldDef::date("next_run_date").string("Next Mailing Date"),
            FieldDef::many2one("currency_id", "res.currency")
                .related("company_id.currency_id")
                .string("Currency")
                .readonly(false),
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .default("_default_company_id"),
            FieldDef::char("available_fields").compute("_compute_available_fields"),
            FieldDef::boolean("is_subscribed")
                .string("Is user subscribed")
                .compute("_compute_is_subscribed"),
            FieldDef::selection("state", SelectionSpec::Static(state_selection()))
                .string("Status")
                .readonly(true)
                .default(v!("activated")),
            // First base-related KPIs
            FieldDef::boolean("kpi_res_users_connected").string("Connected Users"),
            FieldDef::integer("kpi_res_users_connected_value")
                .compute("_compute_kpi_res_users_connected_value"),
            FieldDef::boolean("kpi_mail_message_total").string("Messages Sent"),
            FieldDef::integer("kpi_mail_message_total_value")
                .compute("_compute_kpi_mail_message_total_value"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('user_ids')
            Method::new("_compute_is_subscribed", _compute_is_subscribed).depends(&["user_ids"]),
            Method::new("_compute_available_fields", _compute_available_fields),
            Method::new("_get_kpi_compute_parameters", kpi::_get_kpi_compute_parameters),
            Method::new("_raise_if_not_member_of", kpi::_raise_if_not_member_of),
            Method::new(
                "_compute_kpi_res_users_connected_value",
                kpi::_compute_kpi_res_users_connected_value,
            ),
            Method::new(
                "_compute_kpi_mail_message_total_value",
                kpi::_compute_kpi_mail_message_total_value,
            ),
            // @api.onchange('periodicity')
            Method::new("_onchange_periodicity", _onchange_periodicity).onchange(&["periodicity"]),
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            // ACTIONS
            Method::new("action_subscribe", action_subscribe),
            Method::new("_action_subscribe_users", _action_subscribe_users),
            Method::new("action_unsubscribe", action_unsubscribe),
            Method::new("_action_unsubscribe_users", _action_unsubscribe_users),
            Method::new("action_activate", action_activate),
            Method::new("action_deactivate", action_deactivate),
            Method::new("action_set_periodicity", action_set_periodicity),
            Method::new("action_send", send::action_send),
            Method::new("action_send_manual", send::action_send_manual),
            Method::new("_action_send", send::_action_send),
            Method::new("_action_send_to_user", send::_action_send_to_user),
            Method::new("action_launch_test_wizard", action_launch_test_wizard),
            // @api.model
            Method::new("_cron_send_digest_email", send::_cron_send_digest_email).model(),
            Method::new("_get_unsubscribe_token", send::_get_unsubscribe_token),
            // KPIS
            Method::new("_compute_kpis", kpi::_compute_kpis),
            Method::new("_compute_tips", send::_compute_tips),
            Method::new("_compute_preferences", send::_compute_preferences),
            Method::new("_get_next_run_date", _get_next_run_date),
            Method::new("_compute_timeframes", _compute_timeframes),
            // FORMATTING / TOOLS
            Method::new("_calculate_kpi", kpi::_calculate_kpi),
            Method::new("_get_company_field", kpi::_get_company_field),
            // @api.model
            Method::new("_get_all_kpi_fields", kpi::_get_all_kpi_fields).model(),
            // @api.model
            Method::new("_get_kpi_custom_settings", kpi::_get_kpi_custom_settings).model(),
            Method::new("_get_margin_value", kpi::_get_margin_value),
            Method::new("_check_daily_logs", _check_daily_logs),
            Method::new("_get_next_periodicity", _get_next_periodicity),
            Method::new("_format_currency_amount", _format_currency_amount),
            // The `default=lambda self: self.env.company.id` of `company_id`
            // (digest.py:38) — a named default method (contract §13), not a
            // Python `def`.
            Method::new("_default_company_id", _default_company_id).model(),
        ]
    }
}

// ---------------------------------------------------------------------------
// COMPUTES (digest.py:48-72)
// ---------------------------------------------------------------------------

method! {
    /// `@api.depends('user_ids')` (digest.py:48).
    pub(crate) async fn _compute_is_subscribed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let user = recs.env().user();
        for digest in recs.iter() {
            let user_ids = digest.recs("user_ids").await?;
            digest.set("is_subscribed", user_ids.iter().any(|u| u == user)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_available_fields` (digest.py:53): the `<kpi>_value` fields of
    /// the digest's active KPIs.
    pub(crate) async fn _compute_available_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        for digest in recs.iter() {
            let mut kpis_values_fields: Vec<String> = Vec::new();
            for (field_name, field) in digest.class().fields.iter() {
                if field.ty == FieldType::Boolean
                    && (field_name.starts_with("kpi_")
                        || field_name.starts_with("x_kpi_")
                        || field_name.starts_with("x_studio_kpi_"))
                    && digest.get(field_name).await?.is_truthy()
                {
                    kpis_values_fields.push(format!("{field_name}_value"));
                }
            }
            digest.set("available_fields", kpis_values_fields.join(", ")).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_next_run_date` (digest.py:415): the next mailing date for the
    /// record's periodicity.
    pub(crate) async fn _get_next_run_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.ensure_one()?;
        let periodicity = recs.get("periodicity").await?.to_string();
        let today = odoo_orm::fields_temporal::date_today();
        Ok(Ret::Value(Value::Date(get_next_run_date_impl(&periodicity, today)?)))
    }
}

/// The `date.today() + delta` of `_get_next_run_date` (digest.py:415-425).
pub fn get_next_run_date_impl(periodicity: &str, today: chrono::NaiveDate) -> OdooResult<chrono::NaiveDate> {
    let delta = match periodicity {
        "daily" => RelativeDelta::days(1),
        "weekly" => RelativeDelta::weeks(1),
        "monthly" => RelativeDelta::months(1),
        _ => RelativeDelta::months(3),
    };
    odoo_orm::fields_temporal::add(today, delta)
}

method! {
    /// `_get_next_periodicity` (digest.py:562): the next slower periodicity,
    /// as the `(value, label)` pair.
    pub(crate) async fn _get_next_periodicity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let periodicity = recs.get("periodicity").await?.to_string();
        let (value, label) = get_next_periodicity_impl(&periodicity);
        Ok(Ret::Value(v!([value, label])))
    }
}

/// The periodicity chain of `_get_next_periodicity` (digest.py:562-567).
pub fn get_next_periodicity_impl(periodicity: &str) -> (&'static str, &'static str) {
    if periodicity == "daily" {
        return ("weekly", "weekly");
    }
    if periodicity == "weekly" {
        return ("monthly", "monthly");
    }
    ("quarterly", "quarterly")
}

method! {
    /// `_compute_timeframes` (digest.py:427): the three display timeframes and
    /// their previous ranges, from the company timezone's current datetime.
    pub(crate) async fn _compute_timeframes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_value: Value = p.get("company", Value::Bool(false))?;
        p.done()?;
        let company = recs.env().model("res.company").browse(ids_of_value(&company_value));
        // Python replaces the tzinfo of `datetime.now(UTC)` with the company
        // timezone (`ZoneInfo(tz_name)`); the timeframes only ever add
        // `relativedelta`s, which is tz-independent, so the port carries the
        // naive UTC datetime (see the status file).
        let _tz_name = company.get("tz").await?.as_str().map(str::to_string);
        let start_datetime = chrono::Utc::now().naive_utc();
        Ok(Ret::Value(compute_timeframes_impl(start_datetime)?))
    }
}

/// The timeframe table of `_compute_timeframes` (digest.py:432-443): for each
/// display name, `((current start, current end), (previous start, previous
/// end))`.
pub fn compute_timeframes_impl(start_datetime: NaiveDateTime) -> OdooResult<Value> {
    // `start_datetime + relativedelta(...)` — the deltas carry their sign
    let at = |delta: RelativeDelta| -> OdooResult<Value> {
        Ok(Value::Datetime(odoo_orm::fields_temporal::add(start_datetime, delta)?))
    };
    let range = |from: Value, to: Value| -> Value { Value::from((from, to)) };
    Ok(Value::from_vec(vec![
        Value::from((
            Value::from("Last 24 hours"),
            range(
                range(at(RelativeDelta::days(-1))?, at(RelativeDelta::days(0))?),
                range(at(RelativeDelta::days(-2))?, at(RelativeDelta::days(-1))?),
            ),
        )),
        Value::from((
            Value::from("Last 7 Days"),
            range(
                range(at(RelativeDelta::weeks(-1))?, at(RelativeDelta::weeks(0))?),
                range(at(RelativeDelta::weeks(-2))?, at(RelativeDelta::weeks(-1))?),
            ),
        )),
        Value::from((
            Value::from("Last 30 Days"),
            range(
                range(at(RelativeDelta::months(-1))?, at(RelativeDelta::months(0))?),
                range(at(RelativeDelta::months(-2))?, at(RelativeDelta::months(-1))?),
            ),
        )),
    ]))
}

// ---------------------------------------------------------------------------
// ONCHANGE / CREATE (digest.py:100-110)
// ---------------------------------------------------------------------------

method! {
    /// `@api.onchange('periodicity')` (digest.py:100).
    pub(crate) async fn _onchange_periodicity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let next_run_date = ret_value(
            recs.call("_get_next_run_date", &[], &Object::new()).await?,
            "_get_next_run_date",
        )?;
        recs.set("next_run_date", next_run_date).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `@api.model_create_multi` (digest.py:104): schedule a digest that was
    /// created without a next mailing date.
    pub(crate) async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let digests = ret_records(cx.call_super(recs, args, kwargs).await?, recs, "create")?;
        for digest in digests.iter() {
            if !digest.get("next_run_date").await?.is_truthy() {
                let next_run_date = ret_value(
                    digest.call("_get_next_run_date", &[], &Object::new()).await?,
                    "_get_next_run_date",
                )?;
                digest.set("next_run_date", next_run_date).await?;
            }
        }
        Ok(digests.into())
    }
}

method! {
    /// The `default=lambda self: self.env.company.id` of `company_id`
    /// (digest.py:38), as the named default method of the port (contract §13).
    pub(crate) async fn _default_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let company = recs.env().company().await?;
        Ok(Ret::Value(id_or_false(&company)?))
    }
}

// ---------------------------------------------------------------------------
// ACTIONS (digest.py:112-259)
// ---------------------------------------------------------------------------

method! {
    /// `action_subscribe` (digest.py:116): subscribe the current user when
    /// they are an internal user.
    pub(crate) async fn action_subscribe(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let user = recs.env().user();
        let is_internal = ret_value(
            user.call("_is_internal", &[], &Object::new()).await?,
            "res.users._is_internal",
        )?;
        let user_ids = recs.recs("user_ids").await?;
        if is_internal.is_truthy() && !user_ids.iter().any(|u| u == user) {
            recs.call("_action_subscribe_users", &[rec_ids_value(&user)?], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_action_subscribe_users` (digest.py:120): Private method to manage
    /// subscriptions. Done as sudo() to speedup computation and avoid ACLs
    /// issues.
    pub(crate) async fn _action_subscribe_users(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let users_value: Value = p.get("users", Value::Bool(false))?;
        p.done()?;
        let users = recs.env().model("res.users").browse(ids_of_value(&users_value));
        let sudo = recs.sudo(true);
        let current = sudo.recs("user_ids").await?;
        sudo.set("user_ids", rec_ids_value(&current.union_one(&users)?)?).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_unsubscribe` (digest.py:125): unsubscribe the current user when
    /// they are an internal user.
    pub(crate) async fn action_unsubscribe(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let user = recs.env().user();
        let is_internal = ret_value(
            user.call("_is_internal", &[], &Object::new()).await?,
            "res.users._is_internal",
        )?;
        let user_ids = recs.recs("user_ids").await?;
        if is_internal.is_truthy() && user_ids.iter().any(|u| u == user) {
            recs.call("_action_unsubscribe_users", &[rec_ids_value(&user)?], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_action_unsubscribe_users` (digest.py:129): Private method to manage
    /// subscriptions. Done as sudo() to speedup computation and avoid ACLs
    /// issues.
    pub(crate) async fn _action_unsubscribe_users(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let users_value: Value = p.get("users", Value::Bool(false))?;
        p.done()?;
        let users = recs.env().model("res.users").browse(ids_of_value(&users_value));
        let sudo = recs.sudo(true);
        let current = sudo.recs("user_ids").await?;
        sudo.set("user_ids", rec_ids_value(&current.difference(&users)?)?).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_activate` (digest.py:134).
    pub(crate) async fn action_activate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.set("state", v!("activated")).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_deactivate` (digest.py:137).
    pub(crate) async fn action_deactivate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.set("state", v!("deactivated")).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_set_periodicity` (digest.py:140).
    pub(crate) async fn action_set_periodicity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let periodicity: String = p.get("periodicity", String::new())?;
        p.done()?;
        recs.set("periodicity", Value::from(periodicity)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_launch_test_wizard` (digest.py:250): open the `digest.test`
    /// wizard on this digest.
    pub(crate) async fn action_launch_test_wizard(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.ensure_one()?;
        let mut context = recs.env().context().clone();
        // dict(self.env.context, default_digest_id=self.id, dialog_size='medium')
        context.insert("default_digest_id".to_string(), recs.id()?.to_value());
        context.insert("dialog_size".to_string(), v!("medium"));
        Ok(Ret::Value(v!({
            "context": Value::Object(context),
            "name": "Test Digest",
            "res_model": "digest.test",
            "target": "new",
            "type": "ir.actions.act_window",
            "view_mode": "form",
        })))
    }
}

// ---------------------------------------------------------------------------
// BADLY NAMED / DAILY LOGS (digest.py:540-560)
// ---------------------------------------------------------------------------

method! {
    /// `_format_currency_amount` (digest.py:569): the pre/post symbol form of
    /// the currency around the (already formatted) amount.
    pub(crate) async fn _format_currency_amount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let amount: Value = p.get("amount", Value::Bool(false))?;
        let currency_value: Value = p.get("currency_id", Value::Bool(false))?;
        p.done()?;
        let currency = recs.env().model("res.currency").browse(ids_of_value(&currency_value));
        let position_value = currency.get("position").await?;
        let position = position_value.as_str().unwrap_or_default();
        // symbol = u'{symbol}'.format(symbol=currency_id.symbol or '')
        let symbol_value = currency.get("symbol").await?;
        let symbol = symbol_value.as_str().unwrap_or_default();
        Ok(Ret::Value(Value::from(format_currency_amount_impl(&amount.to_string(), position, symbol))))
    }
}

/// The `u'{pre}{0}{post}'.format(amount, pre=symbol if pre else '',
/// post=symbol if not pre else '')` of `_format_currency_amount`
/// (digest.py:569-572).
pub fn format_currency_amount_impl(amount: &str, position: &str, symbol: &str) -> String {
    match position {
        "before" => format!("{symbol}{amount}"),
        _ => format!("{amount}{symbol}"),
    }
}

method! {
    /// `_check_daily_logs` (digest.py:540): Badly named method that checks
    /// user logs and slowdown the sending of digest emails based on recipients
    /// being away.
    pub(crate) async fn _check_daily_logs(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        // today = datetime.now().replace(microsecond=0)
        let now = chrono::Local::now().naive_local();
        let today = now.with_nanosecond(0).unwrap_or(now);
        let mut to_slowdown = recs.env().model("digest.digest").browse(());
        for digest in recs.iter() {
            let periodicity = digest.get("periodicity").await?.to_string();
            let limit_dt = match periodicity.as_str() {
                "daily" => // 2 days ago
                    odoo_orm::fields_temporal::subtract(today, RelativeDelta::days(2))?,
                "weekly" => // 1 week ago
                    odoo_orm::fields_temporal::subtract(today, RelativeDelta::days(7))?,
                "monthly" => // 1 month ago
                    odoo_orm::fields_temporal::subtract(today, RelativeDelta::months(1))?,
                "quarterly" => // 3 month ago
                    odoo_orm::fields_temporal::subtract(today, RelativeDelta::months(3))?,
                _ => today,
            };
            let user_ids = digest.recs("user_ids").await?;
            let users_logs = recs
                .env()
                .model("res.users.log")
                .sudo(true)
                .search_count(
                    &v!([
                        v!(["create_uid", "in", ids_value_list(&user_ids)?]),
                        v!(["create_date", ">=", Value::Datetime(limit_dt)]),
                    ]),
                    None,
                )
                .await?;
            if users_logs == 0 {
                to_slowdown = to_slowdown.union_one(&digest)?;
            }
        }
        Ok(to_slowdown.into())
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
