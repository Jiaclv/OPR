//! Tests of the `calendar_event.py:96-1597` port (unit
//! calendar-mdl-calendar_event_2): the registration of the pure extension,
//! the pure helpers of `shared.rs`, and the schedule/attendee/privacy logic on
//! a null-cursor fixture (no PostgreSQL; the fixture installs the unit's
//! methods on a hand-built `calendar.event` class, with mirror stubs of the
//! small unit-3 methods the ported bodies dispatch to — `_get_duration`,
//! `_get_recurrent_fields`, `_get_time_fields`, `_get_new_invited_attendees`,
//! `_setup_alarms` — and recording fakes for the base `write`/`unlink`).

use std::sync::{Arc, Mutex};

use chrono::{NaiveDate, NaiveDateTime};

use odoo_orm::prelude::*;

use odoo_orm::environments::Environment;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, MethodCtx};
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::registry::Registry;

use super::*;

// ---------------------------------------------------------------------------
// The fixture
// ---------------------------------------------------------------------------

/// What the recording fakes observed, per test database (each test registers
/// its entry under its own db name, so the tests can run in parallel).
#[derive(Clone, Default)]
struct Observed {
    /// The vals each fake base `write` received.
    writes: Vec<Object>,
    /// The `(model, domain, kwargs)` of each fake `search` of another unit.
    searches: Vec<(String, Value, Object)>,
    /// How often the fake `_setup_alarms` ran.
    setup_alarms: usize,
    /// The `(start, stop)` arguments of each fake `_get_duration`.
    get_duration_args: Vec<(Value, Value)>,
    /// The ids each fake `calendar.attendee.search` returned (a queue).
    attendee_search_ids: Vec<Vec<i64>>,
}

static OBSERVED: Mutex<Vec<(String, Observed)>> = Mutex::new(Vec::new());

fn record(db: &str, update: impl FnOnce(&mut Observed)) {
    let mut all = OBSERVED.lock().unwrap();
    let entry = all.iter_mut().find(|(name, _)| name == db).expect("the test registered its fixture");
    update(&mut entry.1);
}

fn observed_of(db: &str) -> Observed {
    OBSERVED
        .lock()
        .unwrap()
        .iter()
        .find(|(name, _)| name == db)
        .map(|(_, observed)| observed.clone())
        .expect("the test registered its fixture")
}

fn selection(items: &[(&str, &str)]) -> odoo_orm::fields::SelectionSpec {
    odoo_orm::fields::SelectionSpec::Static(
        items.iter().map(|(value, label)| (value.to_string(), label.to_string())).collect(),
    )
}

/// The value a no-argument method call returned (`Ret::None` reads as `False`,
/// like every recordset the port crosses as ids).
async fn call_value(recs: &Records, method: &str) -> OdooResult<Value> {
    shared::ret_value(recs.call(method, &[], &Object::new()).await?, method)
}

fn chain(methods: Vec<Method>) -> Arc<MethodChain> {
    Arc::new(MethodChain::from_methods(methods))
}

/// The base `write` behind the override: records the vals and puts them in the
/// cache (the fixture stand-in for the SQL update).
fn fake_base_write<'a>(recs: &'a Records, args: &'a [Value], kwargs: &'a Object, _cx: &'a mut MethodCtx)
    -> odoo_orm::method::BoxedMethod<'a>
{
    Box::pin(async move {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        record(recs.env().cr().dbname(), |observed| observed.writes.push(vals.clone()));
        for (field, value) in &vals {
            recs.set(field, value.clone()).await?;
        }
        Ok(Ret::Value(v!(true)))
    })
}

/// The base `unlink` behind the override: does nothing.
fn fake_base_unlink<'a>(_recs: &'a Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut MethodCtx)
    -> odoo_orm::method::BoxedMethod<'a>
{
    Box::pin(async move { Ok(Ret::None) })
}

/// `_get_duration(self, start, stop)` (calendar_event.py:2140, unit 3): the
/// duration in hours between the two dates, rounded to 2 decimals. A fixture
/// mirror of the unit-3 method, so `_compute_duration` can run.
fn fake_get_duration<'a>(recs: &'a Records, args: &'a [Value], kwargs: &'a Object, _cx: &'a mut MethodCtx)
    -> odoo_orm::method::BoxedMethod<'a>
{
    Box::pin(async move {
        let mut p = Params::new(args, kwargs);
        let start: Value = p.get("start", Value::Bool(false))?;
        let stop: Value = p.get("stop", Value::Bool(false))?;
        p.done()?;
        record(recs.env().cr().dbname(), |observed| {
            observed.get_duration_args.push((start.clone(), stop.clone()))
        });
        if !start.is_truthy() || !stop.is_truthy() {
            return Ok(Ret::Value(Value::Int(0)));
        }
        let (Some(start), Some(stop)) = (start.as_datetime(), stop.as_datetime()) else {
            return Err(OdooError::internal("fake_get_duration: not datetimes"));
        };
        let hours = (stop - start).num_seconds() as f64 / 3600.0;
        Ok(Ret::Value(Value::from(shared::py_round(hours * 100.0) / 100.0)))
    })
}

/// `_get_recurrent_fields(self)` (calendar_event.py:2148, unit 3): the fixture
/// mirror of the Python set.
fn fake_get_recurrent_fields<'a>(
    recs: &'a Records,
    _args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        let _ = recs;
        Ok(Ret::Value(v!([
            "byday", "until", "rrule_type", "month_by", "event_tz", "rrule", "interval", "count",
            "end_type", "mon", "tue", "wed", "thu", "fri", "sat", "sun", "day", "weekday",
        ])))
    })
}

/// `_get_time_fields(self)` (calendar_event.py:2154, unit 3): the fixture
/// mirror.
fn fake_get_time_fields<'a>(
    recs: &'a Records,
    _args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        let _ = recs;
        Ok(Ret::Value(v!(["start", "stop", "start_date", "stop_date"])))
    })
}

/// `_setup_alarms(self)` (calendar_event.py:1658, unit 3): recorded, does
/// nothing.
fn fake_setup_alarms<'a>(recs: &'a Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut MethodCtx)
    -> odoo_orm::method::BoxedMethod<'a>
{
    Box::pin(async move {
        record(recs.env().cr().dbname(), |observed| observed.setup_alarms += 1);
        Ok(Ret::Value(Value::Object(Object::new())))
    })
}

/// `_get_new_invited_attendees(...)` (calendar_event.py:2074, unit 3): the
/// fixture stub returns nobody.
fn fake_get_new_invited_attendees<'a>(
    recs: &'a Records,
    _args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        let _ = recs;
        Ok(Ret::Records(recs.browse(())))
    })
}

/// `calendar.attendee.search(...)`: records the call and hands back the next
/// queued batch of ids.
fn fake_attendee_search<'a>(recs: &'a Records, args: &'a [Value], kwargs: &'a Object, _cx: &'a mut MethodCtx)
    -> odoo_orm::method::BoxedMethod<'a>
{
    Box::pin(async move {
        let db = recs.env().cr().dbname().to_string();
        let domain = args.first().cloned().unwrap_or(Value::Bool(false));
        record(&db, |observed| observed.searches.push(("calendar.attendee".into(), domain, kwargs.clone())));
        let ids = {
            let mut all = OBSERVED.lock().unwrap();
            let entry = all.iter_mut().find(|(name, _)| *name == db).expect("fixture registered");
            if entry.1.attendee_search_ids.is_empty() {
                Vec::new()
            } else {
                entry.1.attendee_search_ids.remove(0)
            }
        };
        Ok(Ret::Records(recs.env().model("calendar.attendee").browse(ids)))
    })
}

/// `calendar.recurrence.default_get(fields)` (unit 3's model): the fixture
/// mirror returns the weekly defaults.
fn fake_recurrence_default_get<'a>(
    recs: &'a Records,
    args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        let _ = (recs, args);
        Ok(Ret::Value(Value::Object(vals! {"interval": 1, "rrule_type": "weekly"})))
    })
}

/// `res.users.has_group('base.group_system')`: false on the fixture.
fn fake_has_group<'a>(
    recs: &'a Records,
    _args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        let _ = recs;
        Ok(Ret::Value(v!(false)))
    })
}

/// `res.users._is_internal()`: true on the fixture (an internal user).
fn fake_is_internal<'a>(
    recs: &'a Records,
    _args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        let _ = recs;
        Ok(Ret::Value(v!(true)))
    })
}

/// `ir.config_parameter.get_str('web.base.url')`: the fixture base url.
fn fake_get_str<'a>(
    recs: &'a Records,
    _args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        let _ = recs;
        Ok(Ret::Value(v!("http://localhost:8069")))
    })
}

/// `discuss.channel._get_today_bounds()`: a fixed today, 8:00-20:00 UTC.
fn fake_get_today_bounds<'a>(
    recs: &'a Records,
    _args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        let _ = recs;
        let start = NaiveDateTime::parse_from_str("2023-01-03 08:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
        let end = NaiveDateTime::parse_from_str("2023-01-03 20:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
        Ok(Ret::Value(v!([Value::Datetime(start), Value::Datetime(end)])))
    })
}

/// `ir.model.data._xmlid_to_res_id(xml_id, raise_if_not_found=...)`: 42.
fn fake_xmlid_to_res_id<'a>(
    recs: &'a Records,
    _args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        let _ = recs;
        Ok(Ret::Value(v!(42)))
    })
}

/// `ir.model._get_id(model_name)`: the fixture model id 7.
fn fake_ir_model_get_id<'a>(
    recs: &'a Records,
    _args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        let _ = recs;
        Ok(Ret::Value(v!(7)))
    })
}

/// `calendar.recurrence.search(...)`: records the call, finds nothing.
fn fake_recurrence_search<'a>(recs: &'a Records, args: &'a [Value], kwargs: &'a Object, _cx: &'a mut MethodCtx)
    -> odoo_orm::method::BoxedMethod<'a>
{
    Box::pin(async move {
        let db = recs.env().cr().dbname().to_string();
        let domain = args.first().cloned().unwrap_or(Value::Bool(false));
        record(&db, |observed| observed.searches.push(("calendar.recurrence".into(), domain, kwargs.clone())));
        Ok(Ret::Records(recs.env().model("calendar.recurrence").browse(())))
    })
}

/// `_sync_activities(fields)` (calendar_event.py:1608, unit 3): the fixture
/// stub does nothing.
fn fake_sync_activities<'a>(
    recs: &'a Records,
    _args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        let _ = recs;
        Ok(Ret::None)
    })
}

/// `_apply_recurrence_values(values, future=True)` (calendar_event.py:1714,
/// unit 3): the fixture mirror of its empty-values guard — no values, no
/// detached events.
fn fake_apply_recurrence_values<'a>(
    recs: &'a Records,
    args: &'a [Value],
    kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        let mut p = Params::new(args, kwargs);
        let values: Value = p.get("values", Value::Bool(false))?;
        let _future: Value = p.opt("future")?.unwrap_or(Value::Bool(true));
        p.done()?;
        let _ = recs;
        if !values.is_truthy() {
            return Ok(Ret::Records(recs.browse(())));
        }
        Err(OdooError::internal("fake_apply_recurrence_values: the fixture only supports empty values"))
    })
}

/// `discuss.channel._unlink_orphan_meeting_channels()`: does nothing.
fn fake_unlink_orphan_meeting_channels<'a>(
    recs: &'a Records,
    _args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        let _ = recs;
        Ok(Ret::None)
    })
}

/// `calendar.alarm_manager._notify_next_alarm(partner_ids)`: does nothing.
fn fake_notify_next_alarm<'a>(
    recs: &'a Records,
    _args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        let _ = recs;
        Ok(Ret::None)
    })
}

/// `res.users._get_group_ids()`: the fixture user belongs to group 1.
fn fake_get_group_ids<'a>(
    recs: &'a Records,
    _args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        let _ = recs;
        Ok(Ret::Value(v!([1])))
    })
}

/// `ir.access._get_all_access()`: a permissive global-ish rule (group 1,
/// domain `[(1, '=', 1)]`) for every fixture model and operation.
fn fake_get_all_access<'a>(
    recs: &'a Records,
    _args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        let _ = recs;
        let models = [
            "calendar.event",
            "res.users",
            "res.partner",
            "calendar.attendee",
            "calendar.calendar",
            "calendar.recurrence",
            "ir.model",
            "ir.default",
            "discuss.channel",
            "ir.config_parameter",
            "ir.model.data",
            "calendar.alarm_manager",
        ];
        let mut by_model = Object::new();
        for model in models {
            let entries: Vec<Value> = ["read", "write", "create", "unlink"]
                .iter()
                .map(|op| v!([1, 1, *op, v!([v!([1, "=", 1])])]))
                .collect();
            by_model.insert(model.to_string(), Value::from_vec(entries));
        }
        Ok(Ret::Value(Value::Object(by_model)))
    })
}

/// `ir.default._get_model_defaults(model)`: no model defaults on the fixture.
fn fake_get_model_defaults<'a>(
    recs: &'a Records,
    _args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> odoo_orm::method::BoxedMethod<'a> {
    Box::pin(async move {
        let _ = recs;
        Ok(Ret::Value(Value::Object(Object::new())))
    })
}

fn simple_class(name: &str, fields: Vec<FieldDef>) -> ModelClass {
    let mut class = ModelClass::new(name, ModelMeta::new(name));
    for field in fields {
        class.fields.insert(field.name.clone(), field);
    }
    // the log-access columns the field machinery touches (log_access defaults
    // to true)
    for field in [
        FieldDef::many2one("create_uid", "res.users"),
        FieldDef::datetime("create_date"),
        FieldDef::many2one("write_uid", "res.users"),
        FieldDef::datetime("write_date"),
    ] {
        class.fields.insert(field.name.clone(), field);
    }
    class
}

/// Install the base access and field-access checks on a fixture class
/// (`get`/`set` run them through the chain).
fn with_check_access(class: &mut ModelClass) {
    class.methods.insert(
        "check_access".into(),
        chain(vec![Method::new("check_access", odoo_orm::models_access::check_access)]),
    );
    class.methods.insert(
        "check_field_access".into(),
        chain(vec![Method::new("check_field_access", odoo_orm::models_fields_access::check_field_access)]),
    );
}

/// The `calendar.event` fixture class: this unit's methods (each as its own
/// chain), the recording fake base `write`/`unlink` behind the overrides, and
/// the fixture mirrors of the unit-3 helpers the bodies dispatch to.
fn event_class() -> ModelClass {
    let mut class = simple_class(
        "calendar.event",
        vec![
            FieldDef::id(),
            FieldDef::char("name").string("Meeting Subject"),
            FieldDef::html("description"),
            FieldDef::char("location"),
            FieldDef::datetime("start"),
            FieldDef::datetime("stop"),
            FieldDef::date("start_date"),
            FieldDef::date("stop_date"),
            FieldDef::float("duration"),
            FieldDef::boolean("allday"),
            FieldDef::selection("show_as", selection(&[("free", "Free"), ("busy", "Busy")])),
            FieldDef::boolean("is_draft"),
            FieldDef::boolean("active"),
            FieldDef::selection(
                "privacy",
                selection(&[("public", "Public"), ("private", "Private"), ("confidential", "Confidential"), ("members_only", "Members")]),
            ),
            FieldDef::selection(
                "effective_privacy",
                selection(&[("public", "Public"), ("private", "Private"), ("confidential", "Confidential"), ("members_only", "Members")]),
            ),
            FieldDef::char("privacy_placeholder"),
            FieldDef::selection("videocall_source", selection(&[("discuss", "Discuss"), ("custom", "Custom")])),
            FieldDef::char("videocall_location"),
            FieldDef::many2one("videocall_channel_id", "discuss.channel"),
            FieldDef::many2one("user_id", "res.users"),
            FieldDef::many2one("create_uid", "res.users"),
            FieldDef::many2one("calendar_id", "calendar.calendar"),
            FieldDef::many2one("recurrence_id", "calendar.recurrence"),
            FieldDef::many2one("current_attendee", "calendar.attendee"),
            FieldDef::boolean("recurrency"),
            FieldDef::boolean("follow_recurrence"),
            FieldDef::selection(
                "rrule_type_ui",
                selection(&[("daily", "Daily"), ("weekly", "Weekly"), ("monthly", "Monthly"), ("yearly", "Yearly"), ("custom", "Custom")]),
            ),
            FieldDef::selection(
                "rrule_type",
                selection(&[("daily", "Daily"), ("weekly", "Weekly"), ("monthly", "Monthly"), ("yearly", "Yearly")]),
            ),
            FieldDef::char("display_time"),
            FieldDef::char("display_name"),
            FieldDef::char("access_token"),
            FieldDef::char("res_model"),
            FieldDef::integer("res_id"),
            FieldDef::many2one("res_model_id", "ir.model"),
            // the fixture keeps the Reference value as its raw "model,id"
            // string (the selection machinery of the real field is unit 1's)
            FieldDef::char("res_record"),
            FieldDef::many2many("partner_ids", "res.partner", "cal_ev_part_rel", "event_id", "partner_id"),
            // m2m in the fixture: a cached id list is readable offline, while
            // an o2m read would query the database
            FieldDef::many2many("attendee_ids", "calendar.attendee", "cal_ev_att_rel", "event_id", "attendee_id"),
            FieldDef::many2many("alarm_ids", "calendar.alarm", "cal_ev_alm_rel", "event_id", "alarm_id"),
            FieldDef::many2many("invalid_email_partner_ids", "res.partner", "cal_ev_iem_rel", "event_id", "partner_id"),
            FieldDef::many2many("unavailable_partner_ids", "res.partner", "cal_ev_una_rel", "event_id", "partner_id"),
            FieldDef::boolean("is_highlighted"),
            FieldDef::boolean("is_organizer_alone"),
            FieldDef::boolean("user_can_edit"),
            FieldDef::boolean("should_show_status"),
            FieldDef::boolean("display_description"),
            FieldDef::boolean("calendar_is_displayed"),
            FieldDef::integer("attendees_count"),
            FieldDef::integer("accepted_count"),
            FieldDef::integer("declined_count"),
            FieldDef::integer("tentative_count"),
            FieldDef::integer("awaiting_count"),
            FieldDef::char("google_calendar_url"),
        ],
    );
    with_check_access(&mut class);
    for method in CalendarEventMethods.methods() {
        if matches!(method.name, "write" | "unlink") {
            continue; // installed below, over a fake base implementation
        }
        class.methods.insert(method.name.to_string(), chain(vec![method]));
    }
    class.methods.insert("write".into(), chain(vec![Method::new("write", crud::write), Method::new("write", fake_base_write)]));
    class.methods.insert("unlink".into(), chain(vec![Method::new("unlink", crud::unlink), Method::new("unlink", fake_base_unlink)]));
    // the fixture mirrors of the unit-3 helpers
    class.methods.insert("_get_duration".into(), chain(vec![Method::new("_get_duration", fake_get_duration)]));
    class.methods.insert("_get_recurrent_fields".into(), chain(vec![Method::new("_get_recurrent_fields", fake_get_recurrent_fields)]));
    class.methods.insert("_get_time_fields".into(), chain(vec![Method::new("_get_time_fields", fake_get_time_fields)]));
    class.methods.insert("_setup_alarms".into(), chain(vec![Method::new("_setup_alarms", fake_setup_alarms)]));
    class.methods.insert(
        "_get_new_invited_attendees".into(),
        chain(vec![Method::new("_get_new_invited_attendees", fake_get_new_invited_attendees)]),
    );
    class.methods.insert("_sync_activities".into(), chain(vec![Method::new("_sync_activities", fake_sync_activities)]));
    class.methods.insert(
        "_apply_recurrence_values".into(),
        chain(vec![Method::new("_apply_recurrence_values", fake_apply_recurrence_values)]),
    );
    // the base `get_base_url` the write flow reaches through `_set_videocall_location`
    class.methods.insert("get_base_url".into(), chain(vec![Method::new("get_base_url", odoo_orm::models_read::get_base_url)]));
    class
}

/// A registry with `calendar.event` and the comodels the ported bodies touch,
/// on a null cursor, as user 5 in superuser mode (the sanctioned no-database
/// fixture shape: the access checks short-circuit on `su`).
fn fixture(db: &'static str, attendee_search_ids: Vec<Vec<i64>>) -> Records {
    OBSERVED.lock().unwrap().push((
        db.to_string(),
        Observed {
            attendee_search_ids,
            ..Default::default()
        },
    ));
    let mut registry = Registry::init(db, Vec::new());
    registry.set_model("calendar.event", Arc::new(event_class()));

    let mut users = simple_class(
        "res.users",
        vec![
            FieldDef::id(),
            FieldDef::char("name"),
            FieldDef::char("tz"),
            FieldDef::char("email"),
            FieldDef::many2one("partner_id", "res.partner"),
            FieldDef::many2many("writable_calendar_ids", "calendar.calendar", "cal_uw_cal_rel", "user_id", "calendar_id"),
        ],
    );
    with_check_access(&mut users);
    users.methods.insert("has_group".into(), chain(vec![Method::new("has_group", fake_has_group)]));
    users.methods.insert("_is_internal".into(), chain(vec![Method::new("_is_internal", fake_is_internal)]));
    users.methods.insert("_get_group_ids".into(), chain(vec![Method::new("_get_group_ids", fake_get_group_ids)]));
    registry.set_model("res.users", Arc::new(users));

    registry.set_model(
        "res.partner",
        Arc::new(simple_class(
            "res.partner",
            vec![FieldDef::id(), FieldDef::char("name"), FieldDef::char("email"), FieldDef::many2many("user_ids", "res.users", "cal_pu_rel", "partner_id", "user_id")],
        )),
    );
    let mut attendees = simple_class(
        "calendar.attendee",
        vec![FieldDef::id(), FieldDef::many2one("partner_id", "res.partner"), FieldDef::char("state"), FieldDef::many2one("event_id", "calendar.event")],
    );
    with_check_access(&mut attendees);
    attendees.methods.insert("search".into(), chain(vec![Method::new("search", fake_attendee_search)]));
    registry.set_model("calendar.attendee", Arc::new(attendees));

    let mut calendars = simple_class(
        "calendar.calendar",
        vec![
            FieldDef::id(),
            FieldDef::many2one("owner_id", "res.users"),
            FieldDef::selection("calendar_default_privacy", selection(&[("public", "Public"), ("confidential", "Confidential"), ("members_only", "Members")])),
            FieldDef::selection("user_access_role", selection(&[("owner", "Owner"), ("writer", "Writer"), ("reader", "Reader")])),
            FieldDef::many2one("calendar_user_id", "res.users"),
        ],
    );
    with_check_access(&mut calendars);
    registry.set_model("calendar.calendar", Arc::new(calendars));

    let mut recurrences = simple_class(
        "calendar.recurrence",
        vec![
            FieldDef::id(),
            FieldDef::char("name"),
            FieldDef::integer("interval"),
            FieldDef::char("rrule_type"),
            FieldDef::many2one("base_event_id", "calendar.event"),
            FieldDef::many2many("calendar_event_ids", "calendar.event", "cal_rec_ev_rel", "recurrence_id", "event_id"),
        ],
    );
    with_check_access(&mut recurrences);
    recurrences
        .methods
        .insert("default_get".into(), chain(vec![Method::new("default_get", fake_recurrence_default_get)]));
    recurrences.methods.insert("search".into(), chain(vec![Method::new("search", fake_recurrence_search)]));
    // the write flow calls `_setup_alarms` on the (empty) recurrence of the
    // event: the dispatch needs the chain to exist on the class
    recurrences.methods.insert("_setup_alarms".into(), chain(vec![Method::new("_setup_alarms", fake_setup_alarms)]));
    registry.set_model("calendar.recurrence", Arc::new(recurrences));

    let mut config_parameter = simple_class("ir.config_parameter", vec![FieldDef::id()]);
    with_check_access(&mut config_parameter);
    config_parameter.methods.insert("get_str".into(), chain(vec![Method::new("get_str", fake_get_str)]));
    registry.set_model("ir.config_parameter", Arc::new(config_parameter));

    let mut discuss_channel = simple_class("discuss.channel", vec![FieldDef::id(), FieldDef::char("name")]);
    with_check_access(&mut discuss_channel);
    discuss_channel
        .methods
        .insert("_get_today_bounds".into(), chain(vec![Method::new("_get_today_bounds", fake_get_today_bounds)]));
    discuss_channel.methods.insert(
        "_unlink_orphan_meeting_channels".into(),
        chain(vec![Method::new("_unlink_orphan_meeting_channels", fake_unlink_orphan_meeting_channels)]),
    );
    registry.set_model("discuss.channel", Arc::new(discuss_channel));

    let mut ir_model = simple_class("ir.model", vec![FieldDef::id(), FieldDef::char("model"), FieldDef::char("name")]);
    with_check_access(&mut ir_model);
    ir_model.methods.insert("_get_id".into(), chain(vec![Method::new("_get_id", fake_ir_model_get_id)]));
    registry.set_model("ir.model", Arc::new(ir_model));

    let mut alarm_manager = simple_class("calendar.alarm_manager", vec![FieldDef::id()]);
    with_check_access(&mut alarm_manager);
    alarm_manager
        .methods
        .insert("_notify_next_alarm".into(), chain(vec![Method::new("_notify_next_alarm", fake_notify_next_alarm)]));
    registry.set_model("calendar.alarm_manager", Arc::new(alarm_manager));

    // the access machinery reads the rules through `ir.access` (base addon)
    let mut ir_access = simple_class("ir.access", vec![FieldDef::id()]);
    with_check_access(&mut ir_access);
    ir_access.methods.insert("_get_all_access".into(), chain(vec![Method::new("_get_all_access", fake_get_all_access)]));
    registry.set_model("ir.access", Arc::new(ir_access));

    // a cache-miss field read falls back on the model defaults of `ir.default`
    let mut ir_default = simple_class("ir.default", vec![FieldDef::id()]);
    with_check_access(&mut ir_default);
    ir_default
        .methods
        .insert("_get_model_defaults".into(), chain(vec![Method::new("_get_model_defaults", fake_get_model_defaults)]));
    registry.set_model("ir.default", Arc::new(ir_default));

    let mut ir_model_data = simple_class("ir.model.data", vec![FieldDef::id()]);
    with_check_access(&mut ir_model_data);
    ir_model_data
        .methods
        .insert("_xmlid_to_res_id".into(), chain(vec![Method::new("_xmlid_to_res_id", fake_xmlid_to_res_id)]));
    registry.set_model("ir.model.data", Arc::new(ir_model_data));

    let env = Environment::new(odoo::sql_db::Cursor::null(db), 5, Object::new(), true, Arc::new(registry))
        .expect("fixture environment");
    env.model("calendar.event")
}

/// A datetime helper for the tests.
fn dt(y: i32, m: u32, d: u32, h: u32, mi: u32) -> Value {
    Value::Datetime(NaiveDateTime::parse_from_str(&format!("{y:04}-{m:02}-{d:02} {h:02}:{mi:02}:00"), "%Y-%m-%d %H:%M:%S").unwrap())
}

fn date(y: i32, m: u32, d: u32) -> Value {
    Value::Date(NaiveDate::from_ymd_opt(y, m, d).unwrap())
}

// ---------------------------------------------------------------------------
// Registration (the extension is a pure `_inherit` of `calendar.event`)
// ---------------------------------------------------------------------------

#[test]
fn test_defs_registers_the_extension() {
    let defs = defs();
    assert_eq!(defs.len(), 1);
    let meta = defs[0].meta();
    // `_inherit` without `_name`: a pure extension of `calendar.event`
    assert_eq!(meta.name, None);
    assert_eq!(meta.inherit, vec!["calendar.event".to_string()]);
    // the fields belong to the defining unit
    assert!(defs[0].fields().is_empty());
}

#[test]
fn test_methods_match_the_python_definitions() {
    let methods = CalendarEventMethods.methods();
    let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            "_onchange_allday",
            "_compute_calendar_id",
            "_get_calendar_id_domain",
            "_compute_calendar_is_displayed",
            "_compute_should_show_status",
            "_compute_current_attendee",
            "_search_current_attendee",
            "_compute_alarm_ids",
            "_compute_attendees_count",
            "_compute_user_can_edit",
            "_compute_invalid_email_partner_ids",
            "_compute_effective_privacy",
            "_search_effective_privacy",
            "_compute_privacy_placeholder",
            "_compute_is_highlighted",
            "_compute_is_organizer_alone",
            "_compute_display_time",
            "_compute_dates",
            "_compute_duration",
            "_compute_res_record",
            "_inverse_res_record",
            "_compute_stop",
            "_onchange_date",
            "_inverse_dates",
            "_check_closing_date",
            "_check_organizer_validation_conditions",
            "_compute_rrule_type_ui",
            "_compute_recurrence",
            "_compute_display_description",
            "_compute_google_calendar_url",
            "_compute_unavailable_partner_ids",
            "_compute_videocall_location",
            "_calendar_event_ensure_token",
            "_is_partner_unavailable",
            "_set_videocall_location",
            "_compute_videocall_source",
            "_set_discuss_videocall_location",
            "get_discuss_videocall_location",
            "_onchange_name_extract_time",
            "_parse_time_from_title",
            "create",
            "_compute_field_value",
            "_fetch_query",
            "write",
            "_check_private_event_conditions",
            "_compute_display_name",
            "_read_group",
            "_read_grouping_sets",
            "unlink",
            "_unlink_with_sync_and_recurrence_check",
            "copy",
            "action_confirm",
            "action_open_archive_or_unlink_wizard",
            "_mail_get_operation_for_mail_message_operation",
            "_attendees_values",
            "_filtered_persistent",
            "_ensure_videocall_channels",
            "_sync_videocall_channels",
            "_get_videocall_channel_description",
            "_create_videocall_channel",
            "_create_videocall_channel_id",
            "_get_today_domain",
            "_get_default_privacy_domain",
            "_is_event_over",
            "_before_calendar_cascade_unlink",
            "set_discuss_videocall_location",
            "clear_videocall_location",
            "action_open_calendar_event",
            "action_sendmail",
            "action_open_composer",
            "action_join_video_call",
            "action_join_meeting",
            "action_mass_deletion",
            "action_mass_archive",
            "_skip_send_mail_status_update",
        ]
    );
    let flags_of = |name: &str| methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap();
    // @api.model
    assert!(flags_of("_set_videocall_location").model);
    assert!(flags_of("get_discuss_videocall_location").model);
    assert!(flags_of("_read_group").model);
    assert!(flags_of("_read_grouping_sets").model);
    // @api.model_create_multi
    assert!(flags_of("create").create_multi);
    // no decorator on the other methods
    assert!(!flags_of("write").model);
    assert!(!flags_of("unlink").model);
    assert!(!flags_of("_parse_time_from_title").model);
    // @api.onchange
    assert_eq!(flags_of("_onchange_allday").onchange, vec!["allday"]);
    assert_eq!(flags_of("_onchange_date").onchange, vec!["start_date", "stop_date"]);
    assert_eq!(flags_of("_onchange_name_extract_time").onchange, vec!["name"]);
    // @api.constrains
    assert_eq!(flags_of("_check_closing_date").constrains, vec!["start", "stop", "start_date", "stop_date"]);
    // @api.depends
    assert_eq!(flags_of("_compute_dates").depends, vec!["allday", "start", "stop"]);
    assert_eq!(flags_of("_compute_duration").depends, vec!["stop", "start"]);
    assert_eq!(flags_of("_compute_stop").depends, vec!["start", "duration"]);
    assert_eq!(flags_of("_compute_current_attendee").depends, vec!["attendee_ids", "attendee_ids.state"]);
    assert_eq!(
        flags_of("_compute_attendees_count").depends,
        vec!["attendee_ids", "attendee_ids.state", "partner_ids"]
    );
    // @api.depends_context
    assert_eq!(flags_of("_compute_calendar_is_displayed").depends_context, vec!["uid"]);
    assert_eq!(flags_of("_compute_user_can_edit").depends_context, vec!["uid"]);
}

// ---------------------------------------------------------------------------
// The schedule trio: duration, stop, dates, the closing-date constraint
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_compute_duration_uses_get_duration() {
    let recs = fixture("ce2_duration", Vec::new());
    let event = recs.browse(1i64);
    event.set("start", dt(2023, 1, 2, 8, 0)).await.unwrap();
    event.set("stop", dt(2023, 1, 2, 9, 30)).await.unwrap();
    event.call("_compute_duration", &[], &Object::new()).await.unwrap();
    // Python: `(stop - start).total_seconds() / 3600` rounded to 2 decimals
    assert_eq!(event.get("duration").await.unwrap(), Value::Float(1.5));
    // the dynamic call carries the two datetimes, in order
    let observed = observed_of("ce2_duration");
    assert_eq!(observed.get_duration_args.len(), 1);
    assert_eq!(observed.get_duration_args[0].0, dt(2023, 1, 2, 8, 0));
    assert_eq!(observed.get_duration_args[0].1, dt(2023, 1, 2, 9, 30));

    // a stop before the start gives a negative duration (the constraint
    // `_check_closing_date` guards the saved values)
    let event2 = recs.browse(2i64);
    event2.set("start", dt(2023, 1, 2, 8, 0)).await.unwrap();
    event2.set("stop", dt(2023, 1, 2, 7, 0)).await.unwrap();
    event2.call("_compute_duration", &[], &Object::new()).await.unwrap();
    assert_eq!(event2.get("duration").await.unwrap(), Value::Float(-1.0));
}

#[tokio::test]
async fn test_compute_stop_rounds_the_duration_to_the_minute() {
    let recs = fixture("ce2_stop", Vec::new());

    // 1.5 h from 8:00 ends at 9:30
    let event = recs.browse(1i64);
    event.set("start", dt(2023, 1, 2, 8, 0)).await.unwrap();
    event.set("duration", Value::Float(1.5)).await.unwrap();
    event.call("_compute_stop", &[], &Object::new()).await.unwrap();
    assert_eq!(event.get("stop").await.unwrap(), dt(2023, 1, 2, 9, 30));

    // Python: `event.duration or 1.0` — a falsy duration is one hour
    let event2 = recs.browse(2i64);
    event2.set("start", dt(2023, 1, 2, 8, 0)).await.unwrap();
    event2.set("duration", Value::Bool(false)).await.unwrap();
    event2.call("_compute_stop", &[], &Object::new()).await.unwrap();
    assert_eq!(event2.get("stop").await.unwrap(), dt(2023, 1, 2, 9, 0));

    // the minute rounding: 1.007 h * 60 = 60.42 min -> 60 min
    let event3 = recs.browse(3i64);
    event3.set("start", dt(2023, 1, 2, 8, 0)).await.unwrap();
    event3.set("duration", Value::Float(1.007)).await.unwrap();
    event3.call("_compute_stop", &[], &Object::new()).await.unwrap();
    assert_eq!(event3.get("stop").await.unwrap(), dt(2023, 1, 2, 9, 0));

    // an all-day event ends one second before the stop
    let event4 = recs.browse(4i64);
    event4.set("start", dt(2023, 1, 2, 8, 0)).await.unwrap();
    event4.set("duration", Value::Float(1.0)).await.unwrap();
    event4.set("allday", Value::Bool(true)).await.unwrap();
    event4.call("_compute_stop", &[], &Object::new()).await.unwrap();
    assert_eq!(event4.get("stop").await.unwrap(), Value::Datetime(NaiveDateTime::parse_from_str("2023-01-02 08:59:59", "%Y-%m-%d %H:%M:%S").unwrap()));

    // a falsy start leaves the stop falsy
    let event5 = recs.browse(5i64);
    event5.call("_compute_stop", &[], &Object::new()).await.unwrap();
    assert_eq!(event5.get("stop").await.unwrap(), Value::Bool(false));
}

#[tokio::test]
async fn test_compute_dates_follows_allday() {
    let recs = fixture("ce2_dates", Vec::new());

    // an all-day meeting derives its dates from start/stop
    let event = recs.browse(1i64);
    event.set("allday", Value::Bool(true)).await.unwrap();
    event.set("start", dt(2023, 1, 2, 8, 0)).await.unwrap();
    event.set("stop", dt(2023, 1, 3, 18, 0)).await.unwrap();
    event.call("_compute_dates", &[], &Object::new()).await.unwrap();
    assert_eq!(event.get("start_date").await.unwrap(), date(2023, 1, 2));
    assert_eq!(event.get("stop_date").await.unwrap(), date(2023, 1, 3));

    // a timed meeting has no dates
    let event2 = recs.browse(2i64);
    event2.set("start", dt(2023, 1, 2, 8, 0)).await.unwrap();
    event2.set("stop", dt(2023, 1, 3, 18, 0)).await.unwrap();
    event2.call("_compute_dates", &[], &Object::new()).await.unwrap();
    assert_eq!(event2.get("start_date").await.unwrap(), Value::Bool(false));
    assert_eq!(event2.get("stop_date").await.unwrap(), Value::Bool(false));
}

#[tokio::test]
async fn test_check_closing_date_rejects_inverted_ranges() {
    let recs = fixture("ce2_closing", Vec::new());

    // valid timed event
    let event = recs.browse(1i64);
    event.set("name", "Standup").await.unwrap();
    event.set("start", dt(2023, 1, 2, 8, 0)).await.unwrap();
    event.set("stop", dt(2023, 1, 2, 9, 0)).await.unwrap();
    event.call("_check_closing_date", &[], &Object::new()).await.unwrap();

    // stop before start: ValidationError with the meeting name and times
    let bad = recs.browse(2i64);
    bad.set("name", "Backwards").await.unwrap();
    bad.set("start", dt(2023, 1, 2, 9, 0)).await.unwrap();
    bad.set("stop", dt(2023, 1, 2, 8, 0)).await.unwrap();
    let error = bad.call("_check_closing_date", &[], &Object::new()).await.unwrap_err();
    assert!(error.to_string().contains("The ending date and time cannot be earlier"), "{error}");
    assert!(error.to_string().contains("Backwards"), "{error}");

    // an inverted all-day range fails on the dates
    let allday_bad = recs.browse(3i64);
    allday_bad.set("name", "Long ago").await.unwrap();
    allday_bad.set("allday", Value::Bool(true)).await.unwrap();
    allday_bad.set("start_date", date(2023, 1, 4)).await.unwrap();
    allday_bad.set("stop_date", date(2023, 1, 3)).await.unwrap();
    let error = allday_bad.call("_check_closing_date", &[], &Object::new()).await.unwrap_err();
    assert!(error.to_string().contains("The ending date cannot be earlier"), "{error}");

    // a valid all-day range passes
    let allday_ok = recs.browse(4i64);
    allday_ok.set("name", "Holiday").await.unwrap();
    allday_ok.set("allday", Value::Bool(true)).await.unwrap();
    allday_ok.set("start_date", date(2023, 1, 3)).await.unwrap();
    allday_ok.set("stop_date", date(2023, 1, 4)).await.unwrap();
    allday_ok.call("_check_closing_date", &[], &Object::new()).await.unwrap();
}

#[tokio::test]
async fn test_inverse_dates_writes_start_stop_at_8_and_18() {
    let recs = fixture("ce2_inverse_dates", Vec::new());

    // both dates set: the start/stop datetimes are written at 8:00 / 18:00
    let event = recs.browse(1i64);
    event.set("allday", Value::Bool(true)).await.unwrap();
    event.set("start_date", date(2023, 1, 2)).await.unwrap();
    event.set("stop_date", date(2023, 1, 3)).await.unwrap();
    event.call("_inverse_dates", &[], &Object::new()).await.unwrap();
    let observed = observed_of("ce2_inverse_dates");
    assert_eq!(observed.writes.len(), 1);
    assert_eq!(observed.writes[0].get("start"), Some(&dt(2023, 1, 2, 8, 0)));
    assert_eq!(observed.writes[0].get("stop"), Some(&dt(2023, 1, 3, 18, 0)));

    // a single date falls back on the other field and writes the dates back
    let event2 = recs.browse(2i64);
    event2.set("allday", Value::Bool(true)).await.unwrap();
    event2.set("start_date", date(2023, 1, 2)).await.unwrap();
    event2.set("stop", dt(2023, 1, 5, 10, 0)).await.unwrap();
    event2.call("_inverse_dates", &[], &Object::new()).await.unwrap();
    let observed = observed_of("ce2_inverse_dates");
    assert_eq!(observed.writes.len(), 2);
    let written = &observed.writes[1];
    assert_eq!(written.get("start_date"), Some(&dt(2023, 1, 2, 8, 0)));
    assert_eq!(written.get("stop_date"), Some(&dt(2023, 1, 5, 18, 0)));
}

// ---------------------------------------------------------------------------
// The recurrence computes
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_compute_rrule_type_ui() {
    let recs = fixture("ce2_rrule_ui", Vec::new());

    // a recurrence with an interval of 1 keeps its rrule_type
    let event = recs.browse(1i64);
    event.set("recurrency", Value::Bool(true)).await.unwrap();
    let recurrence = recs.env().model("calendar.recurrence").browse(1i64);
    recurrence.set("interval", Value::Int(1)).await.unwrap();
    recurrence.set("rrule_type", Value::Str("weekly".into())).await.unwrap();
    event.set("recurrence_id", Value::Int(1)).await.unwrap();
    event.call("_compute_rrule_type_ui", &[], &Object::new()).await.unwrap();
    assert_eq!(event.get("rrule_type_ui").await.unwrap(), v!("weekly"));

    // any other interval is a custom rule
    let event2 = recs.browse(2i64);
    event2.set("recurrency", Value::Bool(true)).await.unwrap();
    let recurrence2 = recs.env().model("calendar.recurrence").browse(2i64);
    recurrence2.set("interval", Value::Int(2)).await.unwrap();
    event2.set("recurrence_id", Value::Int(2)).await.unwrap();
    event2.call("_compute_rrule_type_ui", &[], &Object::new()).await.unwrap();
    assert_eq!(event2.get("rrule_type_ui").await.unwrap(), v!("custom"));

    // a recurrence-in-progress without a recurrence record takes the defaults
    let event3 = recs.browse(3i64);
    event3.set("recurrency", Value::Bool(true)).await.unwrap();
    event3.call("_compute_rrule_type_ui", &[], &Object::new()).await.unwrap();
    assert_eq!(event3.get("rrule_type_ui").await.unwrap(), v!("weekly"));

    // a non-recurring event keeps its falsy value
    let event4 = recs.browse(4i64);
    event4.call("_compute_rrule_type_ui", &[], &Object::new()).await.unwrap();
    assert_eq!(event4.get("rrule_type_ui").await.unwrap(), Value::Bool(false));
}

// ---------------------------------------------------------------------------
// The description, videocall source and reference computes
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_compute_display_description_and_videocall_source() {
    let recs = fixture("ce2_display", Vec::new());

    let event = recs.browse(1i64);
    event.set("description", Value::Str("<p>Hello</p>".into())).await.unwrap();
    event.call("_compute_display_description", &[], &Object::new()).await.unwrap();
    assert_eq!(event.get("display_description").await.unwrap(), Value::Bool(true));
    event.set("description", Value::Str("<p></p>".into())).await.unwrap();
    event.call("_compute_display_description", &[], &Object::new()).await.unwrap();
    assert_eq!(event.get("display_description").await.unwrap(), Value::Bool(false));

    // a Discuss link marks the source, anything else is custom
    let event2 = recs.browse(2i64);
    event2
        .set("videocall_location", Value::Str("http://localhost:8069/calendar/join_videocall/tok".into()))
        .await
        .unwrap();
    event2.call("_compute_videocall_source", &[], &Object::new()).await.unwrap();
    assert_eq!(event2.get("videocall_source").await.unwrap(), v!("discuss"));
    let event3 = recs.browse(3i64);
    event3.set("videocall_location", Value::Str("https://meet.example.com/x".into())).await.unwrap();
    event3.call("_compute_videocall_source", &[], &Object::new()).await.unwrap();
    assert_eq!(event3.get("videocall_source").await.unwrap(), v!("custom"));
    let event4 = recs.browse(4i64);
    event4.call("_compute_videocall_source", &[], &Object::new()).await.unwrap();
    assert_eq!(event4.get("videocall_source").await.unwrap(), v!("custom"));
}

#[tokio::test]
async fn test_res_record_compute_and_inverse() {
    let recs = fixture("ce2_res_record", Vec::new());

    // the compute builds the "model,id" string
    let event = recs.browse(1i64);
    event.set("res_model", Value::Str("crm.lead".into())).await.unwrap();
    event.set("res_id", Value::Int(42)).await.unwrap();
    event.call("_compute_res_record", &[], &Object::new()).await.unwrap();
    assert_eq!(event.get("res_record").await.unwrap(), v!("crm.lead,42"));

    // a falsy model or id gives False
    let event2 = recs.browse(2i64);
    event2.set("res_model", Value::Str("crm.lead".into())).await.unwrap();
    event2.call("_compute_res_record", &[], &Object::new()).await.unwrap();
    assert_eq!(event2.get("res_record").await.unwrap(), Value::Bool(false));

    // the inverse resolves the model through ir.model._get_id
    let event3 = recs.browse(3i64);
    event3.set("res_record", Value::Str("crm.lead,42".into())).await.unwrap();
    event3.call("_inverse_res_record", &[], &Object::new()).await.unwrap();
    assert_eq!(event3.get("res_model_id").await.unwrap(), Value::Int(7));
    assert_eq!(event3.get("res_id").await.unwrap(), Value::Int(42));

    // a falsy reference clears both fields (a cleared many2one caches None;
    // the fixture's plain-integer res_id caches False as 0, like the Python
    // `int` cache format)
    let event4 = recs.browse(4i64);
    event4.set("res_model_id", Value::Int(7)).await.unwrap();
    event4.set("res_id", Value::Int(42)).await.unwrap();
    event4.call("_inverse_res_record", &[], &Object::new()).await.unwrap();
    assert_eq!(event4.get("res_model_id").await.unwrap(), Value::Null);
    assert_eq!(event4.get("res_id").await.unwrap().is_truthy(), false);
}

// ---------------------------------------------------------------------------
// The title-time parsing
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_parse_time_from_title() {
    let recs = fixture("ce2_title_time", Vec::new());

    // "9-5" assumes 9am to 5pm, in the user timezone (UTC here)
    let event = recs.browse(1i64);
    event.set("name", Value::Str("standup 9-5".into())).await.unwrap();
    event.set("start", dt(2023, 1, 2, 12, 0)).await.unwrap();
    let parsed = event.call("_parse_time_from_title", &[], &Object::new()).await.unwrap();
    let Ret::Value(parsed) = parsed else { panic!("expected a value") };
    let items = parsed.as_slice().unwrap();
    assert_eq!(items[0], dt(2023, 1, 2, 9, 0));
    assert_eq!(items[1], dt(2023, 1, 2, 17, 0));

    // a timezone shifts both ends to UTC (2023-01-02, Brussels = UTC+1)
    let event2 = recs.browse(2i64);
    event2.set("name", Value::Str("sync 9h".into())).await.unwrap();
    event2.set("start", dt(2023, 1, 2, 12, 0)).await.unwrap();
    let brussels = event2.with_context(vals! {"tz": "Europe/Brussels"});
    let parsed = brussels.call("_parse_time_from_title", &[], &Object::new()).await.unwrap();
    let Ret::Value(parsed) = parsed else { panic!("expected a value") };
    let items = parsed.as_slice().unwrap();
    assert_eq!(items[0], dt(2023, 1, 2, 8, 0));
    // no end time: one hour later
    assert_eq!(items[1], dt(2023, 1, 2, 9, 0));

    // an overnight range crosses midnight
    let event3 = recs.browse(3i64);
    event3.set("name", Value::Str("night shift 23:00-01:00".into())).await.unwrap();
    event3.set("start", dt(2023, 1, 2, 12, 0)).await.unwrap();
    let parsed = event3.call("_parse_time_from_title", &[], &Object::new()).await.unwrap();
    let Ret::Value(parsed) = parsed else { panic!("expected a value") };
    let items = parsed.as_slice().unwrap();
    assert_eq!(items[0], dt(2023, 1, 2, 23, 0));
    assert_eq!(items[1], dt(2023, 1, 3, 1, 0));

    // no time in the title: False
    let event4 = recs.browse(4i64);
    event4.set("name", Value::Str("weekly review".into())).await.unwrap();
    event4.set("start", dt(2023, 1, 2, 12, 0)).await.unwrap();
    let parsed = call_value(&event4, "_parse_time_from_title").await.unwrap();
    assert_eq!(parsed, Value::Bool(false));
}

// ---------------------------------------------------------------------------
// The attendee commands and the attendee count compute
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_attendees_values_translates_partner_commands() {
    let recs = fixture(
        "ce2_attendees_values",
        vec![vec![10]], // the calendar.attendee.search result
    );
    let event = recs.browse(1i64);
    event.set("partner_ids", v!([1, 2])).await.unwrap();

    // a Command.set replaces the missing partners only
    let result = event
        .call("_attendees_values", &[v!([v!([6, 0, v!([2, 3])])])], &Object::new())
        .await
        .unwrap();
    let Ret::Value(result) = result else { panic!("expected commands") };
    let commands = result.as_slice().unwrap();
    // [2, attendee 10] removes the attendee of partner 1, [0, 0, ...] adds partner 3
    assert_eq!(commands.len(), 2);
    assert_eq!(commands[0], v!([2, 10]));
    assert_eq!(commands[1], v!([0, 0, vals! {"partner_id": 3}]));
    // the search looked on this event, for the removed partner only
    let observed = observed_of("ce2_attendees_values");
    assert_eq!(observed.searches.len(), 1);
    let domain = observed.searches[0].1.as_slice().unwrap();
    assert_eq!(domain[0], v!(["event_id", "in", v!([1])]));
    assert_eq!(domain[1], v!(["partner_id", "in", v!([1])]));

    // a plain list of ids stands for a Command.set
    let result = event.call("_attendees_values", &[v!([2, 3])], &Object::new()).await.unwrap();
    let Ret::Value(result) = result else { panic!("expected commands") };
    let commands = result.as_slice().unwrap();
    // the second search found no attendee left to remove: only the create remains
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0], v!([0, 0, vals! {"partner_id": 3}]));
    let observed = observed_of("ce2_attendees_values");
    assert_eq!(observed.searches.len(), 2);

    // a link command of an already-attending partner adds nobody
    let result = event.call("_attendees_values", &[v!([v!([4, 2])])], &Object::new()).await.unwrap();
    let Ret::Value(result) = result else { panic!("expected commands") };
    assert_eq!(result, Value::Array(Vec::new()));
    let observed = observed_of("ce2_attendees_values");
    assert_eq!(observed.searches.len(), 3);

    // an empty self does not search: only create commands come out
    let empty = recs.browse(());
    let result = empty.call("_attendees_values", &[v!([v!([4, 9])])], &Object::new()).await.unwrap();
    let Ret::Value(result) = result else { panic!("expected commands") };
    assert_eq!(result, v!([v!([0, 0, vals! {"partner_id": 9}])]));
    let observed = observed_of("ce2_attendees_values");
    assert_eq!(observed.searches.len(), 3);
}

#[tokio::test]
async fn test_compute_attendees_count_states() {
    let recs = fixture("ce2_attendees_count", Vec::new());
    let attendees = recs.env().model("calendar.attendee");
    attendees.browse(11i64).set("state", Value::Str("accepted".into())).await.unwrap();
    attendees.browse(12i64).set("state", Value::Str("declined".into())).await.unwrap();
    attendees.browse(13i64).set("state", Value::Str("declined".into())).await.unwrap();

    let event = recs.browse(1i64);
    event.set("partner_ids", v!([1, 2, 3])).await.unwrap();
    event.set("attendee_ids", v!([11, 12, 13])).await.unwrap();
    event.call("_compute_attendees_count", &[], &Object::new()).await.unwrap();
    assert_eq!(event.get("accepted_count").await.unwrap(), Value::Int(1));
    assert_eq!(event.get("declined_count").await.unwrap(), Value::Int(2));
    assert_eq!(event.get("tentative_count").await.unwrap(), Value::Int(0));
    assert_eq!(event.get("attendees_count").await.unwrap(), Value::Int(3));
    // attendees - accepted - declined - tentative
    assert_eq!(event.get("awaiting_count").await.unwrap(), Value::Int(0));
}

#[tokio::test]
async fn test_compute_current_attendee() {
    let recs = fixture("ce2_current_attendee", Vec::new());
    // the fixture user (uid 5) is partner 1
    recs.env().user().set("partner_id", Value::Int(1)).await.unwrap();
    let attendees = recs.env().model("calendar.attendee");
    attendees.browse(11i64).set("partner_id", Value::Int(1)).await.unwrap();
    attendees.browse(12i64).set("partner_id", Value::Int(2)).await.unwrap();

    let event = recs.browse(1i64);
    event.set("attendee_ids", v!([12, 11])).await.unwrap();
    event.call("_compute_current_attendee", &[], &Object::new()).await.unwrap();
    assert_eq!(event.get("current_attendee").await.unwrap(), Value::Int(11));

    // nobody matches: False (the cache format of a cleared many2one is None)
    let event2 = recs.browse(2i64);
    event2.set("attendee_ids", v!([12])).await.unwrap();
    event2.call("_compute_current_attendee", &[], &Object::new()).await.unwrap();
    assert_eq!(event2.get("current_attendee").await.unwrap(), Value::Null);
}

// ---------------------------------------------------------------------------
// The write flow and the private-event conditions
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_write_videocall_channel_shortcut_skips_the_recurrence_machinery() {
    let recs = fixture("ce2_write_shortcut", Vec::new());
    let event = recs.browse(1i64);
    event
        .call(
            "write",
            &[vals! {"videocall_channel_id": 3}.into()],
            &Object::new(),
        )
        .await
        .unwrap();
    // Attaching the Discuss channel is no business change: the base write ran
    // with exactly the given vals, nothing else
    let observed = observed_of("ce2_write_shortcut");
    assert_eq!(observed.writes.len(), 1);
    assert_eq!(observed.writes[0].get("videocall_channel_id"), Some(&Value::Int(3)));
    assert_eq!(observed.writes[0].len(), 1);
    assert_eq!(observed.setup_alarms, 0);
}

#[tokio::test]
async fn test_write_time_fields_set_follow_recurrence_and_update_alarms() {
    let recs = fixture("ce2_write_time", Vec::new());
    let event = recs.browse(1i64);
    event.set("name", Value::Str("Meeting".into())).await.unwrap();
    event
        .call("write", &[vals! {"start": dt(2023, 1, 2, 8, 0)}.into()], &Object::new())
        .await
        .unwrap();
    let observed = observed_of("ce2_write_time");
    assert_eq!(observed.writes.len(), 1);
    // a time change on a plain event marks it as a recurrence exception
    assert_eq!(observed.writes[0].get("start"), Some(&dt(2023, 1, 2, 8, 0)));
    assert_eq!(observed.writes[0].get("follow_recurrence"), Some(&Value::Bool(false)));
    // the alarm bookkeeping ran for the recurrence-less event (the
    // recurrence_id branch, then the event branch)
    assert_eq!(observed.setup_alarms, 2);
}

#[tokio::test]
async fn test_check_private_event_conditions() {
    let recs = fixture("ce2_private", Vec::new());
    let env = recs.env();
    env.user().set("partner_id", Value::Int(1)).await.unwrap();

    // public events are not private
    let event = recs.browse(1i64);
    event.set("effective_privacy", Value::Str("public".into())).await.unwrap();
    assert_eq!(call_value(&event, "_check_private_event_conditions").await.unwrap(), Value::Bool(false));

    // confidential events are visible to internal users
    let event2 = recs.browse(2i64);
    event2.set("effective_privacy", Value::Str("confidential".into())).await.unwrap();
    assert_eq!(call_value(&event2, "_check_private_event_conditions").await.unwrap(), Value::Bool(false));

    // a private event of somebody else, with no attendee, creator or calendar link
    let event3 = recs.browse(3i64);
    event3.set("effective_privacy", Value::Str("private".into())).await.unwrap();
    event3.set("user_id", Value::Int(6)).await.unwrap();
    assert_eq!(call_value(&event3, "_check_private_event_conditions").await.unwrap(), Value::Bool(true));

    // the organizer always sees their own event
    let event4 = recs.browse(4i64);
    event4.set("effective_privacy", Value::Str("private".into())).await.unwrap();
    event4.set("user_id", Value::Int(5)).await.unwrap();
    assert_eq!(call_value(&event4, "_check_private_event_conditions").await.unwrap(), Value::Bool(false));

    // an attendee sees the event
    let event5 = recs.browse(5i64);
    event5.set("effective_privacy", Value::Str("private".into())).await.unwrap();
    event5.set("user_id", Value::Int(6)).await.unwrap();
    event5.set("partner_ids", v!([1])).await.unwrap();
    assert_eq!(call_value(&event5, "_check_private_event_conditions").await.unwrap(), Value::Bool(false));

    // members_only: visible to the calendar members (owner/writer) only
    let event6 = recs.browse(6i64);
    event6.set("effective_privacy", Value::Str("members_only".into())).await.unwrap();
    event6.set("user_id", Value::Int(6)).await.unwrap();
    let calendar = env.model("calendar.calendar").browse(1i64);
    calendar.set("user_access_role", Value::Str("writer".into())).await.unwrap();
    event6.set("calendar_id", Value::Int(1)).await.unwrap();
    assert_eq!(call_value(&event6, "_check_private_event_conditions").await.unwrap(), Value::Bool(false));

    // a member-only event without calendar access stays private
    let event7 = recs.browse(7i64);
    event7.set("effective_privacy", Value::Str("members_only".into())).await.unwrap();
    event7.set("user_id", Value::Int(6)).await.unwrap();
    assert_eq!(call_value(&event7, "_check_private_event_conditions").await.unwrap(), Value::Bool(true));
}

// ---------------------------------------------------------------------------
// The domains and the small action methods
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_get_calendar_id_domain_and_today_domain() {
    let recs = fixture("ce2_domains", Vec::new());

    // `_get_calendar_id_domain`: calendars where the user is a writer/owner
    let result = recs.call("_get_calendar_id_domain", &[], &Object::new()).await.unwrap();
    let Ret::Value(domain) = result else { panic!("expected a domain") };
    let items = domain.as_slice().unwrap();
    assert_eq!(items.len(), 1);
    let leaf = items[0].as_slice().unwrap();
    assert_eq!(leaf[0], v!("calendar_user_ids"));
    assert_eq!(leaf[1], v!("any"));
    let sub = leaf[2].as_slice().unwrap();
    assert_eq!(sub[0], v!(["user_id", "=", recs.env().uid()]));
    assert_eq!(sub[1], v!(["access_role", "in", v!(["writer", "owner"])]));

    // `_get_today_domain`: the bounds of discuss.channel bound start/stop
    // (the polish-notation conjunction of the two conditions)
    let singleton = recs.browse(1i64);
    let result = singleton.call("_get_today_domain", &[], &Object::new()).await.unwrap();
    let Ret::Value(domain) = result else { panic!("expected a domain") };
    let items = domain.as_slice().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0], v!("&"));
    assert_eq!(items[1], v!(["start", "<=", dt(2023, 1, 3, 20, 0)]));
    assert_eq!(items[2], v!(["stop", ">=", dt(2023, 1, 3, 8, 0)]));
}

#[tokio::test]
async fn test_search_effective_privacy_domains() {
    let recs = fixture("ce2_search_privacy", Vec::new());

    // 'in' builds the four fallback branches
    let result = recs
        .call("_search_effective_privacy", &[v!("in"), v!(["private"])], &Object::new())
        .await
        .unwrap();
    let Ret::Value(domain) = result else { panic!("expected a domain") };
    let text = domain.to_string();
    assert!(text.contains("privacy"), "{text}");
    assert!(text.contains("calendar_id.calendar_default_privacy"), "{text}");
    assert!(text.contains("user_id.primary_calendar_id.calendar_default_privacy"), "{text}");

    // another operator is not supported (Python returns NotImplemented)
    let error = recs
        .call("_search_effective_privacy", &[v!("="), v!("private")], &Object::new())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("only supports 'in' and 'not in'"), "{error}");
}

#[tokio::test]
async fn test_is_event_over() {
    let recs = fixture("ce2_event_over", Vec::new());

    // a timed event in the past is over
    let event = recs.browse(1i64);
    event.set("stop", dt(2020, 1, 1, 8, 0)).await.unwrap();
    assert_eq!(call_value(&event, "_is_event_over").await.unwrap(), Value::Bool(true));
    // ... a future one is not
    let event2 = recs.browse(2i64);
    event2.set("stop", dt(2099, 1, 1, 8, 0)).await.unwrap();
    assert_eq!(call_value(&event2, "_is_event_over").await.unwrap(), Value::Bool(false));
    // an all-day event compares its stop_date with today
    let event3 = recs.browse(3i64);
    event3.set("allday", Value::Bool(true)).await.unwrap();
    event3.set("stop_date", date(2020, 1, 1)).await.unwrap();
    assert_eq!(call_value(&event3, "_is_event_over").await.unwrap(), Value::Bool(true));
    let event4 = recs.browse(4i64);
    event4.set("allday", Value::Bool(true)).await.unwrap();
    event4.set("stop_date", date(2099, 1, 1)).await.unwrap();
    assert_eq!(call_value(&event4, "_is_event_over").await.unwrap(), Value::Bool(false));
}

#[tokio::test]
async fn test_action_confirm_and_status_getters() {
    let recs = fixture("ce2_actions", Vec::new());
    let event = recs.browse(1i64);
    event.set("is_draft", Value::Bool(true)).await.unwrap();
    event.set("show_as", Value::Str("free".into())).await.unwrap();

    event.call("action_confirm", &[], &Object::new()).await.unwrap();
    assert_eq!(event.get("is_draft").await.unwrap(), Value::Bool(false));
    assert_eq!(event.get("show_as").await.unwrap(), v!("busy"));

    // the overridable mail-skip getter mirrors is_draft
    assert_eq!(call_value(&event, "_skip_send_mail_status_update").await.unwrap(), Value::Bool(false));
    let draft = recs.browse(2i64);
    draft.set("is_draft", Value::Bool(true)).await.unwrap();
    assert_eq!(call_value(&draft, "_skip_send_mail_status_update").await.unwrap(), Value::Bool(true));

    // the dummy frontend stubs answer True
    assert_eq!(call_value(&event, "set_discuss_videocall_location").await.unwrap(), Value::Bool(true));
    assert_eq!(call_value(&event, "clear_videocall_location").await.unwrap(), Value::Bool(true));
}

#[tokio::test]
async fn test_action_open_composer() {
    let recs = fixture("ce2_composer", Vec::new());

    // no attendees: UserError
    let empty = recs.browse(1i64);
    let error = empty.call("action_open_composer", &[], &Object::new()).await.unwrap_err();
    assert!(error.to_string().contains("There are no attendees on these events"), "{error}");

    // with attendees: the mail.compose.message action
    let event = recs.browse(1i64);
    event.set("partner_ids", v!([1, 2])).await.unwrap();
    let result = event.call("action_open_composer", &[], &Object::new()).await.unwrap();
    let Ret::Value(action) = result else { panic!("expected an action") };
    assert_eq!(action.get("type"), Some(&v!("ir.actions.act_window")));
    assert_eq!(action.get("name"), Some(&v!("Contact Attendees")));
    assert_eq!(action.get("res_model"), Some(&v!("mail.compose.message")));
    let context = action.get("context").and_then(Value::as_object).unwrap();
    assert_eq!(context.get("default_model"), Some(&v!("calendar.event")));
    assert_eq!(context.get("default_res_ids"), Some(&v!([1])));
    assert_eq!(context.get("default_template_id"), Some(&Value::Int(42)));
    assert_eq!(context.get("default_partner_ids"), Some(&v!([1, 2])));
    assert_eq!(context.get("default_composition_mode"), Some(&v!("comment")));
}

#[tokio::test]
async fn test_action_join_meeting_and_video_call() {
    let recs = fixture("ce2_join", Vec::new());
    let event = recs.browse(1i64);
    event.set("partner_ids", v!([1, 2])).await.unwrap();
    event
        .set("videocall_location", Value::Str("http://localhost:8069/calendar/join_videocall/tok".into()))
        .await
        .unwrap();

    // joining writes a link command for the missing partner only
    event.call("action_join_meeting", &[v!(3)], &Object::new()).await.unwrap();
    let observed = observed_of("ce2_join");
    assert_eq!(observed.writes.len(), 1);
    assert_eq!(observed.writes[0].get("partner_ids"), Some(&v!([v!([4, 3])])));

    // an already-invited partner triggers no write
    event.call("action_join_meeting", &[v!(2)], &Object::new()).await.unwrap();
    let observed = observed_of("ce2_join");
    assert_eq!(observed.writes.len(), 1);

    // the video-call action opens the meeting url
    let result = event.call("action_join_video_call", &[], &Object::new()).await.unwrap();
    let Ret::Value(action) = result else { panic!("expected an action") };
    assert_eq!(action.get("type"), Some(&v!("ir.actions.act_url")));
    assert_eq!(
        action.get("url"),
        Some(&v!("http://localhost:8069/calendar/join_videocall/tok"))
    );
    assert_eq!(action.get("target"), Some(&v!("new")));
}

#[tokio::test]
async fn test_action_mass_deletion_self_only_unlinks() {
    let recs = fixture("ce2_mass_deletion", Vec::new());
    let event = recs.browse(1i64);
    event.set("name", Value::Str("To delete".into())).await.unwrap();
    // `self.unlink()` goes through the override: the alarm-filtered unlink
    // flow runs and the super chain completes
    event.call("action_mass_deletion", &[v!("self_only")], &Object::new()).await.unwrap();
    // the unlink looked for recurrences owning this event as base event
    let observed = observed_of("ce2_mass_deletion");
    assert_eq!(observed.searches.len(), 1);
    let (model, domain, _) = &observed.searches[0];
    assert_eq!(model, "calendar.recurrence");
    assert_eq!(domain.as_slice().unwrap(), &[v!(["base_event_id", "in", v!([1])])]);
}

#[tokio::test]
async fn test_calendar_event_ensure_token_creates_one() {
    let recs = fixture("ce2_token", Vec::new());
    let event = recs.browse(1i64);

    // no token yet: a uuid4 is written through sudo and read back
    let token = call_value(&event, "_calendar_event_ensure_token").await.unwrap();
    let token = token.as_str().expect("a token string");
    assert_eq!(token.len(), 36, "{token}");
    assert_eq!(token.chars().filter(|c| *c == '-').count(), 4, "{token}");
    let observed = observed_of("ce2_token");
    assert_eq!(observed.writes.len(), 1);
    let written = observed.writes[0].get("access_token").and_then(Value::as_str).expect("written token");
    assert_eq!(written, token, "the write carries the new token");

    // an existing token is returned as-is, without a write
    let event2 = recs.browse(2i64);
    event2.set("access_token", Value::Str("known-token".into())).await.unwrap();
    let token2 = call_value(&event2, "_calendar_event_ensure_token").await.unwrap();
    assert_eq!(token2, v!("known-token"));
    let observed = observed_of("ce2_token");
    assert_eq!(observed.writes.len(), 1);
}

#[tokio::test]
async fn test_get_discuss_videocall_location() {
    let recs = fixture("ce2_discuss_location", Vec::new());
    let location = call_value(&recs, "get_discuss_videocall_location").await.unwrap();
    let location = location.as_str().expect("a location string");
    // Python: f"{self.get_base_url()}/{self.DISCUSS_ROUTE}/{uuid.uuid4().hex}"
    assert!(location.starts_with("http://localhost:8069/calendar/join_videocall/"), "{location}");
    let token = location.rsplit('/').next().expect("a token");
    assert_eq!(token.len(), 32, "{location}");
    assert!(token.chars().all(|c| c.is_ascii_hexdigit()), "{location}");
}

#[tokio::test]
async fn test_onchange_allday_shows_free() {
    let recs = fixture("ce2_onchange_allday", Vec::new());
    let event = recs.browse(1i64);
    event.set("allday", Value::Bool(true)).await.unwrap();
    event.set("show_as", Value::Str("busy".into())).await.unwrap();

    // a timed event keeps its show_as
    let event2 = recs.browse(2i64);
    event2.set("show_as", Value::Str("busy".into())).await.unwrap();
    let both = event.union_one(&event2).unwrap();
    both.call("_onchange_allday", &[], &Object::new()).await.unwrap();
    assert_eq!(event.get("show_as").await.unwrap(), v!("free"));
    assert_eq!(event2.get("show_as").await.unwrap(), v!("busy"));
}

#[tokio::test]
async fn test_onchange_name_extract_time_quick_create() {
    let recs = fixture("ce2_onchange_name", Vec::new());
    let event = recs.browse(1i64);
    event.set("name", Value::Str("catchup 9-5".into())).await.unwrap();
    event.set("start", dt(2023, 1, 2, 12, 0)).await.unwrap();
    event.set("allday", Value::Bool(true)).await.unwrap();

    // outside the quick-create form nothing happens
    event.call("_onchange_name_extract_time", &[], &Object::new()).await.unwrap();
    assert_eq!(event.get("allday").await.unwrap(), Value::Bool(true));

    // inside the quick-create form the times from the title are applied
    let quick = event.with_context(vals! {"is_quick_create_form": true});
    quick.call("_onchange_name_extract_time", &[], &Object::new()).await.unwrap();
    assert_eq!(event.get("allday").await.unwrap(), Value::Bool(false));
    assert_eq!(event.get("start").await.unwrap(), dt(2023, 1, 2, 9, 0));
    assert_eq!(event.get("stop").await.unwrap(), dt(2023, 1, 2, 17, 0));
}
