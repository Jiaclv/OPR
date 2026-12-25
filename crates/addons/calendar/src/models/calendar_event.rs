//! Port of `odoo/addons/calendar/models/calendar_event.py` L1-95 (unit
//! calendar-mdl-calendar_event): the module constants and
//! `get_weekday_occurence`, plus the class head of `calendar.event` —
//! `_name` / `_description` / `_order` / `_inherit` / the two class
//! attributes, the full field table (lines 169-336), the two SQL constraints
//! and the `@api.model` methods that sit before the field definitions
//! (`get_state_selections`, `default_get`, `_default_partners`,
//! `_default_start`, `_default_stop`, `_get_model_selection` — with the two
//! `default=lambda self: ...` lambdas registered as `_default_user_id` /
//! `_default_access_token` and `_tz_get`, the selection callable imported
//! from `base/models/res_partner.py`).
//!
//! The methods whose `def` lies in lines 338-1597 are the
//! `calendar_event_2.rs` unit (do not register them here) and the rest of the
//! file is the `calendar_event_3.rs` unit. The constants the Python file
//! imports from `calendar_recurrence.py` (`RRULE_TYPE_SELECTION`,
//! `END_TYPE_SELECTION`, `MONTH_BY_SELECTION`, `WEEKDAY_SELECTION`,
//! `BYDAY_SELECTION`) and from `calendar_attendee.py`
//! (`CalendarAttendee.STATE_SELECTION`) are written here as their import-time
//! values; point them at the owning units after the merge.

use std::sync::Arc;

use chrono::{Datelike as _, NaiveDate, NaiveDateTime};

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldArgs, FieldDef, IndexSpec, SelectionSpec};
use odoo_orm::method;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;

// ---------------------------------------------------------------------------
// The module constants and helpers of calendar_event.py:44-93
// ---------------------------------------------------------------------------

/// `SORT_ALIASES` (calendar_event.py:44): defined for the search-order
/// aliases of the calendar views; nothing of the tree imports it today.
pub const SORT_ALIASES: &[(&str, &str)] = &[("start", "sort_start"), ("start_date", "sort_start")];

/// `RRULE_TYPE_SELECTION_UI` (calendar_event.py:49).
pub const RRULE_TYPE_SELECTION_UI: &[(&str, &str)] = &[
    ("daily", "Daily"),
    ("weekly", "Weekly"),
    ("monthly", "Monthly"),
    ("yearly", "Yearly"),
    ("custom", "Custom"),
];

const HOUR: &str = r"(?:[01]?\d|2[0-3])"; // 0-23
const MINUTES: &str = r"(?:[0-5]\d)"; // :00-:59
const SUFFIX: &str = r"(?:h|hr|am|pm|a\.m\.?|p\.m\.?)";
const RANGE_DELIM: &str = r"(?:-|–|to)";

/// The `TIME_REGEX` of calendar_event.py:69-77 (`re.IGNORECASE | re.VERBOSE`):
/// match the common ways to represent a time (9h, 9H, 9:00, 09:00, 9 am, 9am,
/// 9a.m., 21h, 21:30, 9-10, 9-11h...) with the optional end of a range.
///
/// The Python pattern guards the bare-hour alternative with a lookahead
/// (`HOUR(?=\s*{RANGE_DELIM}\s*{LOOSE_TIME})`) so that a single hour like
/// 'meeting 5' does not match while ranges like '5-7pm' do; the `regex` crate
/// has no lookaround, so the pattern here matches the range with an optional
/// group and the *consumer* must discard a bare-hour match whose end group is
/// empty (the scanner of `calendar_event_2::shared::search_time_in_title`,
/// which resumes the search one character after a discarded match — verified
/// equivalent to the Python scanning order).
pub static TIME_REGEX: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    // Python: `LOOSE_TIME = rf'(?:{HOUR_WITH_MINUTES}|{HOUR_WITH_SUFFIX}|{HOUR})'`
    let loose_time = format!(r"(?:{HOUR}:{MINUTES}\s*{SUFFIX}?|{HOUR}\s*{SUFFIX}|{HOUR})");
    regex::Regex::new(&format!(
        r"(?i)(?:^|\s)({HOUR}:{MINUTES}\s*{SUFFIX}?|{HOUR}\s*{SUFFIX}|{HOUR})(?:\s*{RANGE_DELIM}\s*({loose_time}))?(?:$|\s)"
    ))
    .expect("TIME_REGEX is a valid regex")
});

/// `get_weekday_occurence(date)` (calendar_event.py:80).
///
/// :returns: ocurrence
///
/// ```text
/// >>> get_weekday_occurence(date(2019, 12, 17))
/// 3  # third Tuesday of the month
///
/// >>> get_weekday_occurence(date(2019, 12, 25))
/// -1  # last Friday of the month
/// ```
pub fn get_weekday_occurence(date: NaiveDate) -> i64 {
    let occurence_in_month = (f64::from(date.day()) / 7.0).ceil() as i64;
    if occurence_in_month == 4 || occurence_in_month == 5 {
        // fourth or fifth week on the month -> last
        return -1;
    }
    occurence_in_month
}

// ---------------------------------------------------------------------------
// The selection data imported from the sibling models at import time
// ---------------------------------------------------------------------------

/// `CalendarAttendee.STATE_SELECTION` (calendar_attendee.py, unit
/// calendar-mdl-calendar_alarm) — the result of `get_state_selections`.
pub const STATE_SELECTION: &[(&str, &str)] = &[
    ("accepted", "Yes"),
    ("declined", "No"),
    ("tentative", "Maybe"),
    ("needsAction", "Needs Action"),
];

/// `RRULE_TYPE_SELECTION` (calendar_recurrence.py, unit
/// calendar-mdl-calendar_event_type).
pub const RRULE_TYPE_SELECTION: &[(&str, &str)] = &[
    ("daily", "Days"),
    ("weekly", "Weeks"),
    ("monthly", "Months"),
    ("yearly", "Years"),
];

/// `END_TYPE_SELECTION` (calendar_recurrence.py).
pub const END_TYPE_SELECTION: &[(&str, &str)] = &[
    ("count", "Number of repetitions"),
    ("end_date", "End date"),
    ("forever", "Forever"),
];

/// `MONTH_BY_SELECTION` (calendar_recurrence.py).
pub const MONTH_BY_SELECTION: &[(&str, &str)] = &[("date", "Date of month"), ("day", "Day of month")];

/// `WEEKDAY_SELECTION` (calendar_recurrence.py).
pub const WEEKDAY_SELECTION: &[(&str, &str)] = &[
    ("MON", "Monday"),
    ("TUE", "Tuesday"),
    ("WED", "Wednesday"),
    ("THU", "Thursday"),
    ("FRI", "Friday"),
    ("SAT", "Saturday"),
    ("SUN", "Sunday"),
];

/// `BYDAY_SELECTION` (calendar_recurrence.py).
pub const BYDAY_SELECTION: &[(&str, &str)] = &[
    ("1", "First"),
    ("2", "Second"),
    ("3", "Third"),
    ("4", "Fourth"),
    ("-1", "Last"),
];

fn selection(items: &[(&str, &str)]) -> SelectionSpec {
    SelectionSpec::Static(items.iter().map(|(value, label)| (value.to_string(), label.to_string())).collect())
}

// ---------------------------------------------------------------------------
// The defining class of `calendar.event` (calendar_event.py:96-336)
// ---------------------------------------------------------------------------

/// The `DISCUSS_ROUTE` class attribute of `calendar.event`
/// (calendar_event.py:104).
pub const DISCUSS_ROUTE: &str = "calendar/join_videocall";

/// `class CalendarEvent(models.Model)` (calendar_event.py:96).
pub struct CalendarEvent;

impl ModelDef for CalendarEvent {
    fn module(&self) -> &'static str {
        "calendar"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            // `_inherit = ["mail.thread", "mail.activity.mixin"]`
            inherit: vec!["mail.thread".to_string(), "mail.activity.mixin".to_string()],
            ..ModelMeta::new("calendar.event")
                .description("Calendar Event") // _description
                .order("start desc") // _order
                // `_access_token_unique = models.Constraint(...)`
                .sql_constraint(SqlConstraint::new(
                    "_access_token_unique",
                    "unique(access_token)",
                    "Access token should be unique",
                ))
                // `_check_no_recurrent_draft = models.Constraint(...)`
                .sql_constraint(SqlConstraint::new(
                    "_check_no_recurrent_draft",
                    "CHECK(NOT (is_draft AND recurrency))",
                    "A recurring event cannot be a draft.",
                ))
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        let fields = vec![
            // description
            FieldDef::char("name").string("Meeting Subject").required(true).copy(true),
            FieldDef::many2one("calendar_id", "calendar.calendar")
                .string("Calendar")
                .index(IndexSpec::BTree)
                .compute("_compute_calendar_id")
                .store(true)
                .readonly(false)
                .ondelete("cascade")
                .domain(DomainSpec::Callable(Arc::new(
                    |recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx| {
                        Box::pin(async move { recs.call("_get_calendar_id_domain", &[], &Object::new()).await })
                    },
                ))),
            FieldDef::integer("calendar_color").related("calendar_id.color"),
            FieldDef::boolean("calendar_is_displayed").string("Display Calendar").compute("_compute_calendar_is_displayed"),
            FieldDef::html("description").string("Description").help(
                "When synchronization with an external calendar is active, this description is synchronized \
                 with the one of the associated meeting in that external calendar. Any update will be propagated there \
                 and vice versa.",
            ),
            FieldDef::boolean("is_draft").string("Is draft").help(
                "When True, this field mutes the notifications of the event. It allows to save the event without \
                 confirming it and avoids notifying attendees with update messages because some information was unknown at \
                 the creation of the event. To prevent event's flow issues, the draft state should be set at the creation \
                 of the event and never reset once it is removed.",
            ),
            FieldDef::many2one("user_id", "res.users")
                .string("Organizer")
                .default("_default_user_id")
                .index(IndexSpec::BTreeNotNull),
            FieldDef::many2one("partner_id", "res.partner")
                .string("Scheduled by")
                .related("user_id.partner_id")
                .readonly(true),
            FieldDef::char("location").string("Location").tracking(true),
            FieldDef::html("notes").string("Notes"), // Unlike description, internal use only
            FieldDef::char("videocall_location").string("Meeting URL").compute("_compute_videocall_location").store(true).copy(true),
            FieldDef::char("access_token").string("Invitation Token").default("_default_access_token").copy(false).readonly(true),
            FieldDef::char("google_calendar_url")
                .string("Google Calendar URL")
                .compute("_compute_google_calendar_url")
                .help("Link to manually add the meeting to Google Calendar"),
            FieldDef::selection("videocall_source", selection(&[("discuss", "Discuss"), ("custom", "Custom")]))
                .compute("_compute_videocall_source"),
            FieldDef::many2one("videocall_channel_id", "discuss.channel").string("Discuss Channel").index(IndexSpec::BTreeNotNull),
            // visibility
            FieldDef::selection(
                "privacy",
                selection(&[("public", "Public"), ("private", "Private"), ("confidential", "Only internal users"), ("members_only", "Calendar Members Only")]),
            )
            .string("Privacy")
            .help("People to whom this event will be visible."),
            FieldDef::char("privacy_placeholder").compute("_compute_privacy_placeholder"),
            FieldDef::selection(
                "effective_privacy",
                selection(&[
                    ("public", "Public"),
                    ("private", "Private"),
                    ("confidential", "Only internal users"),
                    ("members_only", "Shared Calendar Members Only"),
                ]),
            )
            .string("Effective Privacy")
            .help("Whether the event is private, considering the user privacy")
            .compute("_compute_effective_privacy")
            .search("_search_effective_privacy"),
            FieldDef::selection("show_as", selection(&[("free", "Available"), ("busy", "Busy")]))
                .string("Show as")
                .default(v!("busy"))
                .required(true)
                .help(
                    "If the time is shown as 'busy', this event will be visible to other people with either the full \
                     information or simply 'busy' written depending on its privacy. Use this option to let other people know \
                     that you are unavailable during that period of time. \n If the event is shown as 'free', other users know \
                     that you are available during that period of time.",
                ),
            FieldDef::boolean("is_highlighted").compute("_compute_is_highlighted").string("Is the Event Highlighted"),
            FieldDef::boolean("is_organizer_alone")
                .compute("_compute_is_organizer_alone")
                .string("Is the Organizer Alone")
                .help(
                    "Check if the organizer is alone in the event, i.e. if the organizer is the only one that hasn't declined\n\
                     the event (only if the organizer is not the only attendee)",
                ),
            // filtering
            FieldDef::boolean("active")
                .string("Active")
                .default(v!(true))
                .tracking(true)
                .help(
                    "If the active field is set to false, it will allow you to hide the event alarm information without removing it.",
                ),
            FieldDef::many2many("categ_ids", "calendar.event.type", "meeting_category_rel", "event_id", "type_id").string("Tags"),
            // timing
            FieldDef::datetime("start")
                .string("Start")
                .required(true)
                .tracking(true)
                .default("_default_start")
                .index(true)
                .help("Start date of an event, without time for full days events"),
            FieldDef::datetime("stop")
                .string("Stop")
                .required(true)
                .tracking(true)
                .default("_default_stop")
                .compute("_compute_stop")
                .readonly(false)
                .store(true)
                .help("Stop date of an event, without time for full days events"),
            FieldDef::char("display_time").string("Event Time").compute("_compute_display_time"),
            FieldDef::boolean("allday").string("All Day Duration").default(v!(false)),
            FieldDef::date("start_date").string("Start Date").store(true).tracking(true).compute("_compute_dates").inverse("_inverse_dates"),
            FieldDef::date("stop_date").string("End Date").store(true).tracking(true).compute("_compute_dates").inverse("_inverse_dates"),
            FieldDef::float("duration").string("Duration").compute("_compute_duration").store(true).readonly(false),
            // linked document
            {
                let mut res_id = FieldDef::many2one_reference("res_id").string("Document ID");
                if let FieldArgs::Many2oneReference { model_field } = &mut res_id.args {
                    *model_field = Some("res_model".to_string());
                }
                res_id
            },
            FieldDef::many2one("res_model_id", "ir.model").string("Document Model").ondelete("cascade").index(true),
            FieldDef::char("res_model").string("Document Model Name").related("res_model_id.model").readonly(true).store(true),
            FieldDef::char("res_model_name").related("res_model_id.name"),
            FieldDef::reference("res_record", SelectionSpec::Method("_get_model_selection"))
                .string("Linked to")
                .compute("_compute_res_record")
                .inverse("_inverse_res_record"),
            // messaging
            FieldDef::one2many("meeting_activity_ids", "mail.activity", "calendar_event_id").string("Meeting Activities"),
            // attendees
            FieldDef::one2many("attendee_ids", "calendar.attendee", "event_id").string("Participant"),
            FieldDef::many2one("current_attendee", "calendar.attendee")
                .compute("_compute_current_attendee")
                .search("_search_current_attendee"),
            FieldDef::selection("current_status", selection(STATE_SELECTION))
                .string("Attending?")
                .related("current_attendee.state")
                .readonly(false),
            FieldDef::boolean("should_show_status").compute("_compute_should_show_status"),
            FieldDef::many2many("partner_ids", "res.partner", "calendar_event_res_partner_rel", "calendar_event_id", "res_partner_id")
                .string("Attendees")
                .default("_default_partners"),
            FieldDef::many2many("invalid_email_partner_ids", "res.partner", "", "", "").compute("_compute_invalid_email_partner_ids"),
            FieldDef::many2many("unavailable_partner_ids", "res.partner", "", "", "")
                .string("Unavailable Attendees")
                .compute("_compute_unavailable_partner_ids"),
            // alarms
            {
                let mut alarm_ids = FieldDef::many2many(
                    "alarm_ids",
                    "calendar.alarm",
                    "calendar_alarm_calendar_event_rel",
                    "calendar_event_id",
                    "calendar_alarm_id",
                )
                .compute("_compute_alarm_ids")
                .store(true)
                .readonly(false)
                .string("Reminders")
                .help("Notifications sent to all attendees to remind of the meeting.");
                if let FieldArgs::Many2many { ondelete, .. } = &mut alarm_ids.args {
                    *ondelete = Some("restrict".to_string());
                }
                alarm_ids
            },
            // RECURRENCE FIELD
            FieldDef::boolean("recurrency").string("Recurrent"),
            FieldDef::many2one("recurrence_id", "calendar.recurrence").string("Recurrence Rule").index(IndexSpec::BTreeNotNull),
            FieldDef::boolean("follow_recurrence").default(v!(false)), // Indicates if an event follows the recurrence, i.e. is not an exception
            FieldDef::selection(
                "recurrence_update",
                selection(&[("self_only", "This event"), ("future_events", "This and following events"), ("all_events", "All events")]),
            )
            .store(false)
            .copy(false)
            .default(v!("self_only"))
            .help(
                "Choose what to do with other events in the recurrence. Updating All Events is not allowed when dates or time is modified",
            ),
            // Those field are pseudo-related fields of recurrence_id.
            // They can't be "real" related fields because it should work at record creation
            // when recurrence_id is not created yet.
            // If some of these fields are set and recurrence_id does not exists,
            // a `calendar.recurrence.rule` will be dynamically created.
            FieldDef::char("rrule").string("Recurrent Rule").compute("_compute_recurrence").readonly(false),
            FieldDef::selection("rrule_type_ui", selection(RRULE_TYPE_SELECTION_UI))
                .string("Repeat")
                .compute("_compute_rrule_type_ui")
                .readonly(false)
                .help("Let the event automatically repeat at that interval"),
            FieldDef::selection("rrule_type", selection(RRULE_TYPE_SELECTION))
                .string("Recurrence")
                .help("Let the event automatically repeat at that interval")
                .compute("_compute_recurrence")
                .readonly(false),
            FieldDef::selection("event_tz", SelectionSpec::Method("_tz_get")).string("Timezone").compute("_compute_recurrence").readonly(false),
            FieldDef::selection("end_type", selection(END_TYPE_SELECTION))
                .string("Recurrence Termination")
                .compute("_compute_recurrence")
                .readonly(false),
            FieldDef::integer("interval")
                .string("Repeat On")
                .compute("_compute_recurrence")
                .readonly(false)
                .help("Repeat every (Days/Week/Month/Year)"),
            FieldDef::integer("count")
                .string("Number of Repetitions")
                .help("Repeat x times")
                .compute("_compute_recurrence")
                .readonly(false),
            FieldDef::boolean("mon").compute("_compute_recurrence").readonly(false),
            FieldDef::boolean("tue").compute("_compute_recurrence").readonly(false),
            FieldDef::boolean("wed").compute("_compute_recurrence").readonly(false),
            FieldDef::boolean("thu").compute("_compute_recurrence").readonly(false),
            FieldDef::boolean("fri").compute("_compute_recurrence").readonly(false),
            FieldDef::boolean("sat").compute("_compute_recurrence").readonly(false),
            FieldDef::boolean("sun").compute("_compute_recurrence").readonly(false),
            FieldDef::selection("month_by", selection(MONTH_BY_SELECTION)).string("Option").compute("_compute_recurrence").readonly(false),
            FieldDef::integer("day").string("Date of month").compute("_compute_recurrence").readonly(false),
            FieldDef::selection("weekday", selection(WEEKDAY_SELECTION)).compute("_compute_recurrence").readonly(false),
            FieldDef::selection("byday", selection(BYDAY_SELECTION)).string("By day").compute("_compute_recurrence").readonly(false),
            FieldDef::date("until").compute("_compute_recurrence").readonly(false),
            // UI Fields.
            FieldDef::boolean("display_description").compute("_compute_display_description"),
            FieldDef::integer("attendees_count").compute("_compute_attendees_count"),
            FieldDef::integer("accepted_count").compute("_compute_attendees_count"),
            FieldDef::integer("declined_count").compute("_compute_attendees_count"),
            FieldDef::integer("tentative_count").compute("_compute_attendees_count"),
            FieldDef::integer("awaiting_count").compute("_compute_attendees_count"),
            FieldDef::boolean("user_can_edit").compute("_compute_user_can_edit"),
        ];
        fields
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("get_state_selections", get_state_selections).model(),
            // @api.model
            Method::new("default_get", default_get).model(),
            // @api.model — the `default=lambda self: ...` lambdas and the
            // imported `_tz_get` selection callable, registered as model
            // methods (the port resolves `SelectionSpec::Method` through the
            // chain)
            Method::new("_default_partners", _default_partners).model(),
            Method::new("_default_start", _default_start).model(),
            Method::new("_default_stop", _default_stop).model(),
            Method::new("_default_user_id", _default_user_id).model(),
            Method::new("_default_access_token", _default_access_token).model(),
            Method::new("_tz_get", _tz_get).model(),
            // @api.model
            Method::new("_get_model_selection", _get_model_selection).model(),
        ]
    }
}

// ---------------------------------------------------------------------------
// The @api.model methods (calendar_event.py:106-166) and the default lambdas
// ---------------------------------------------------------------------------

/// The classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(CalendarEvent)]
}

method! {
    /// `get_state_selections(self)` (calendar_event.py:107).
    pub async fn get_state_selections(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from_vec(
            STATE_SELECTION.iter().map(|(value, label)| v!([*value, *label])),
        )))
    }
}

method! {
    /// `default_get(self, fields)` (calendar_event.py:111): super
    /// default_model='crm.lead' for easier use in addons.
    pub async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields_list: Vec<String> = p.get("fields", Vec::new())?;
        p.done()?;
        // Python: `context = dict(self.env.context)` with the conditional
        // updates of default_res_model / default_res_model_id
        let mut context = recs.env().context().clone();
        let default_res_model = context.get("default_res_model").cloned().unwrap_or(Value::Bool(false));
        let default_res_model_id = context.get("default_res_model_id").cloned().unwrap_or(Value::Bool(false));
        if default_res_model.is_truthy() && !default_res_model_id.is_truthy() {
            let model_id = ret_value(
                recs.env().model("ir.model").call("_get_id", &[default_res_model.clone()], &Object::new()).await?,
                "ir.model._get_id",
            )?;
            context.insert("default_res_model_id".into(), model_id);
        }
        if default_res_model_id.is_truthy() && !default_res_model.is_truthy() {
            // Python: `self.env['ir.model'].browse(
            //     self.env.context['default_res_model_id']).sudo().model`
            let ir_model = recs
                .env()
                .model("ir.model")
                .browse(default_res_model_id.as_i64().map(Id::Db).into_iter().collect::<Vec<_>>())
                .sudo(true);
            let model_name = if ir_model.is_empty() { Value::Bool(false) } else { ir_model.get("model").await? };
            context.insert("default_res_model".into(), model_name);
        }

        // Python: `super(CalendarEvent, self.with_context(context)).default_get(fields)`
        let defaults = ret_value(
            cx.call_super(&recs.with_context(ContextReplace(context.clone())), args, kwargs).await?,
            "default_get",
        )?;
        let mut defaults = defaults.as_object().cloned().unwrap_or_default();

        // support active_model / active_id as replacement of default_* if not already given
        let in_fields = |name: &str| fields_list.iter().any(|field| field == name);
        if !defaults.contains_key("res_model_id") && in_fields("res_model_id") {
            if let Some(active_model) = context.get("active_model").filter(|value| value.is_truthy()) {
                if active_model.as_str() != Some("calendar.event") {
                    let model_id = ret_value(
                        recs.env().model("ir.model").call("_get_id", &[active_model.clone()], &Object::new()).await?,
                        "ir.model._get_id",
                    )?;
                    defaults.insert("res_model_id".into(), model_id);
                    if let Some(active_model) = context.get("active_model") {
                        defaults.insert("res_model".into(), active_model.clone());
                    }
                }
            }
        }
        if !defaults.contains_key("res_id")
            && in_fields("res_id")
            && defaults.get("res_model_id").map(Value::is_truthy).unwrap_or(false)
        {
            // Python: `context.get('active_id')` must be truthy
            if let Some(active_id) = context.get("active_id").filter(|value| value.is_truthy()) {
                defaults.insert("res_id".into(), active_id.clone());
            }
        }
        if defaults.get("is_draft").map(Value::is_truthy).unwrap_or(false)
            && in_fields("show_as")
            && !context.contains_key("default_show_as")
        {
            defaults.insert("show_as".into(), v!("free"));
        }
        Ok(Ret::Value(Value::Object(defaults)))
    }
}

method! {
    /// `_default_partners(self)` (calendar_event.py:139): when active_model is
    /// res.partner, the current partners should be attendees.
    pub async fn _default_partners(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let partners = recs.env().user().recs("partner_id").await?;
        let active_id = recs.env().context().get("active_id").and_then(Value::as_i64).filter(|id| *id != 0);
        let partner_context = recs.env().context().get("active_model").and_then(Value::as_str) == Some("res.partner");
        let already_invited =
            active_id.map(|id| partners.ids().iter().any(|partner_id| partner_id.as_i64() == Some(id))).unwrap_or(false);
        if partner_context && active_id.is_some() && !already_invited {
            return Ok(Ret::Records(
                partners.union_one(&recs.env().model("res.partner").browse(Id::Db(active_id.unwrap())))?,
            ));
        }
        Ok(Ret::Records(partners))
    }
}

/// The rounding of `_default_start` (calendar_event.py:150): `now +
/// (datetime.min - now) % timedelta(minutes=30)` — the next half-hour
/// boundary (`now` itself when it is exact).
fn default_start_at(now: NaiveDateTime) -> NaiveDateTime {
    use chrono::Timelike;
    let secs = i64::from(now.hour()) * 3600 + i64::from(now.minute()) * 60 + i64::from(now.second());
    let delta = (1800 - secs % 1800) % 1800;
    now + chrono::Duration::seconds(delta)
}

method! {
    /// `_default_start(self)` (calendar_event.py:148).
    pub async fn _default_start(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        let now = odoo_orm::fields_temporal::datetime_now();
        Ok(Ret::Value(Value::Datetime(default_start_at(now))))
    }
}

method! {
    /// `_default_stop(self)` (calendar_event.py:153).
    pub async fn _default_stop(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `duration_hours = self.get_default_duration()`
        // (calendar_event.py:2173, unit calendar-mdl-calendar_event_3)
        let duration_hours = ret_value(recs.call("get_default_duration", &[], &Object::new()).await?, "get_default_duration")?;
        let duration_hours = duration_hours.to_f64().unwrap_or(1.0);
        let now = odoo_orm::fields_temporal::datetime_now();
        let start = default_start_at(now);
        Ok(Ret::Value(Value::Datetime(start + chrono::Duration::minutes((duration_hours * 60.0) as i64))))
    }
}

method! {
    /// The `default=lambda self: self.env.user` of `user_id`
    /// (calendar_event.py:184).
    pub async fn _default_user_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(recs.env().user().id()?.to_value()))
    }
}

method! {
    /// The `default=lambda self: str(uuid.uuid4())` of `access_token`
    /// (calendar_event.py:190).
    pub async fn _default_access_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from(uuid::Uuid::new_v4().to_string())))
    }
}

method! {
    /// `_tz_get(self)` (calendar_event.py:296 through the module-level
    /// `_tz_get` imported from `base/models/res_partner.py:138`): the
    /// selection list of the timezones, `Etc/*` sorted last like the Python
    /// key `tz if not tz.startswith('Etc/') else '_'`.
    pub async fn _tz_get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        let mut tzs: Vec<String> = odoo_tools::date_utils::all_timezones().to_vec();
        tzs.sort_by_key(|tz| if tz.starts_with("Etc/") { "_".to_string() } else { tz.clone() });
        Ok(Ret::Value(Value::from_vec(tzs.iter().map(|tz| v!([tz.as_str(), tz.as_str()])))))
    }
}

method! {
    /// `_get_model_selection(self)` (calendar_event.py:160): the selection of
    /// the `res_record` reference field.
    pub async fn _get_model_selection(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let models = ret_records(
            recs.env()
                .model("ir.model")
                .sudo(true)
                .call(
                    "search",
                    &[v!([
                        v!(["is_mail_activity", "=", true]),
                        v!(["abstract", "=", false]),
                        v!(["transient", "=", false]),
                        v!(["model", "not in", v!(["ir.cron", "ir.actions.server", "base.automation"])]),
                    ])],
                    &Object::new(),
                )
                .await?,
            recs,
            "ir.model.search",
        )?;
        let mut pairs = Vec::with_capacity(models.len());
        for model in models.iter() {
            let model_name = model.get("model").await?;
            let name = model.get("name").await?;
            pairs.push(v!([model_name, name]));
        }
        Ok(Ret::Value(Value::from_vec(pairs)))
    }
}

/// The helpers the dynamic calls of this unit share (the convention of the
/// ported mail/calendar units: recordsets cross as ids).
fn ret_value(ret: Ret, _what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(recs) => Ok(Value::from_vec(recs.ids().iter().map(Id::to_value))),
    }
}

fn ret_records(ret: Ret, carrier: &Records, _what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(carrier.browse(())),
        Ret::Value(value) => {
            let mut ids = Vec::new();
            match &value {
                Value::Int(id) => ids.push(Id::Db(*id)),
                items @ (Value::Array(_) | Value::Tuple(_)) => {
                    if let Some(items) = items.as_slice() {
                        ids.extend(items.iter().filter_map(|item| item.as_i64().map(Id::Db)));
                    }
                }
                _ => {}
            }
            Ok(carrier.browse(ids))
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::MethodSpec;
    use odoo_orm::method::{Method, MethodCtx};
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    use super::*;

    #[test]
    fn test_get_weekday_occurence_doctest() {
        // the doctest of calendar_event.py:84-88
        assert_eq!(get_weekday_occurence(NaiveDate::from_ymd_opt(2019, 12, 17).unwrap()), 3);
        assert_eq!(get_weekday_occurence(NaiveDate::from_ymd_opt(2019, 12, 25).unwrap()), -1);
        // the whole month: weeks 1-3 keep their rank, 22nd on is "last"
        assert_eq!(get_weekday_occurence(NaiveDate::from_ymd_opt(2019, 12, 1).unwrap()), 1);
        assert_eq!(get_weekday_occurence(NaiveDate::from_ymd_opt(2019, 12, 7).unwrap()), 1);
        assert_eq!(get_weekday_occurence(NaiveDate::from_ymd_opt(2019, 12, 14).unwrap()), 2);
        assert_eq!(get_weekday_occurence(NaiveDate::from_ymd_opt(2019, 12, 21).unwrap()), 3);
        assert_eq!(get_weekday_occurence(NaiveDate::from_ymd_opt(2019, 12, 22).unwrap()), -1);
        assert_eq!(get_weekday_occurence(NaiveDate::from_ymd_opt(2019, 12, 31).unwrap()), -1);
    }

    #[test]
    fn test_time_regex_matches_times_and_ranges() {
        let regex = &*TIME_REGEX;
        // whole matches (the full match consumes the delimiter spaces)
        assert!(regex.is_match("meeting 9h"));
        assert!(regex.is_match("sync 9:30-10:00"));
        assert!(regex.is_match("call 9 am"));
        assert!(regex.is_match("shift 5-7pm"));
        // the lookahead case: a bare hour with no range does not match
        assert_eq!(regex_captures_bare_without_end("meeting 5"), Some(true));
        // ... but a range still does
        assert!(regex_captures_bare_without_end("meeting 5-7pm") == Some(false));
    }

    /// Whether the first match of ``text`` is a bare hour without an end group
    /// (the shape the Python lookahead excludes).
    fn regex_captures_bare_without_end(text: &str) -> Option<bool> {
        let captures = TIME_REGEX.captures(text)?;
        let bare = captures[1].chars().all(|c| c.is_ascii_digit());
        Some(bare && captures.get(2).is_none())
    }

    #[test]
    fn test_default_start_rounds_up_to_the_half_hour() {
        let parse = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap();
        // `now + (datetime.min - now) % timedelta(minutes=30)`
        assert_eq!(
            default_start_at(parse("2023-01-02 10:47:00")),
            parse("2023-01-02 11:00:00")
        );
        assert_eq!(
            default_start_at(parse("2023-01-02 11:00:00")),
            parse("2023-01-02 11:00:00")
        );
        assert_eq!(
            default_start_at(parse("2023-01-02 10:31:00")),
            parse("2023-01-02 11:00:00")
        );
        assert_eq!(
            default_start_at(parse("2023-01-02 10:30:00")),
            parse("2023-01-02 10:30:00")
        );
    }

    #[test]
    fn test_meta_defines_the_model() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        let meta = defs[0].meta();
        assert_eq!(meta.name.as_deref(), Some("calendar.event"));
        assert_eq!(meta.description.as_deref(), Some("Calendar Event"));
        assert_eq!(meta.order.as_deref(), Some("start desc"));
        assert_eq!(meta.inherit, vec!["mail.thread".to_string(), "mail.activity.mixin".to_string()]);
        // the two `models.Constraint`s
        let sql = &meta.sql_constraints;
        assert_eq!(sql.len(), 2);
        assert_eq!(sql[0].name, "_access_token_unique");
        assert_eq!(sql[0].definition, "unique(access_token)");
        assert_eq!(sql[1].name, "_check_no_recurrent_draft");
        assert_eq!(sql[1].definition, "CHECK(NOT (is_draft AND recurrency))");
    }

    #[test]
    fn test_fields_match_the_python_table() {
        let fields = CalendarEvent.fields();
        let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name",
                "calendar_id",
                "calendar_color",
                "calendar_is_displayed",
                "description",
                "is_draft",
                "user_id",
                "partner_id",
                "location",
                "notes",
                "videocall_location",
                "access_token",
                "google_calendar_url",
                "videocall_source",
                "videocall_channel_id",
                "privacy",
                "privacy_placeholder",
                "effective_privacy",
                "show_as",
                "is_highlighted",
                "is_organizer_alone",
                "active",
                "categ_ids",
                "start",
                "stop",
                "display_time",
                "allday",
                "start_date",
                "stop_date",
                "duration",
                "res_id",
                "res_model_id",
                "res_model",
                "res_model_name",
                "res_record",
                "meeting_activity_ids",
                "attendee_ids",
                "current_attendee",
                "current_status",
                "should_show_status",
                "partner_ids",
                "invalid_email_partner_ids",
                "unavailable_partner_ids",
                "alarm_ids",
                "recurrency",
                "recurrence_id",
                "follow_recurrence",
                "recurrence_update",
                "rrule",
                "rrule_type_ui",
                "rrule_type",
                "event_tz",
                "end_type",
                "interval",
                "count",
                "mon",
                "tue",
                "wed",
                "thu",
                "fri",
                "sat",
                "sun",
                "month_by",
                "day",
                "weekday",
                "byday",
                "until",
                "display_description",
                "attendees_count",
                "accepted_count",
                "declined_count",
                "tentative_count",
                "awaiting_count",
                "user_can_edit",
            ]
        );
        let field_of = |name: &str| fields.iter().find(|field| field.name == name).unwrap();
        // a few load-bearing shapes
        assert_eq!(field_of("start").required, Some(true));
        assert_eq!(field_of("show_as").required, Some(true));
        assert_eq!(field_of("user_id").index, Some(IndexSpec::BTreeNotNull));
        assert_eq!(field_of("calendar_id").index, Some(IndexSpec::BTree));
        assert_eq!(field_of("partner_id").related.as_deref(), Some("user_id.partner_id"));
        assert_eq!(field_of("res_model").related.as_deref(), Some("res_model_id.model"));
        assert_eq!(field_of("current_status").related.as_deref(), Some("current_attendee.state"));
        assert_eq!(field_of("res_id").ty, odoo_orm::fields::FieldType::Many2oneReference);
        let FieldArgs::Many2oneReference { model_field } = &field_of("res_id").args else {
            panic!("res_id is not a many2one_reference");
        };
        assert_eq!(model_field.as_deref(), Some("res_model"));
        assert_eq!(field_of("location").has_tracking(), true);
        assert_eq!(field_of("start").has_tracking(), true);
        // the recurrence pseudo-related fields all compute `_compute_recurrence`
        for name in ["rrule", "rrule_type", "event_tz", "end_type", "interval", "count", "mon", "byday", "until"] {
            let compute = field_of(name).compute.as_ref().and_then(MethodSpec::as_name);
            assert_eq!(compute, Some("_compute_recurrence"), "{name}");
        }
        // defaults
        assert_eq!(field_of("show_as").default.as_ref().and_then(MethodSpec::as_name), None);
        assert_eq!(field_of("follow_recurrence").default.as_ref().and_then(MethodSpec::as_name), None);
        assert_eq!(field_of("start").default.as_ref().and_then(MethodSpec::as_name), Some("_default_start"));
        assert_eq!(field_of("stop").default.as_ref().and_then(MethodSpec::as_name), Some("_default_stop"));
        assert_eq!(field_of("user_id").default.as_ref().and_then(MethodSpec::as_name), Some("_default_user_id"));
        assert_eq!(
            field_of("access_token").default.as_ref().and_then(MethodSpec::as_name),
            Some("_default_access_token")
        );
        assert_eq!(
            field_of("partner_ids").default.as_ref().and_then(MethodSpec::as_name),
            Some("_default_partners")
        );
        // the m2m shapes
        let alarm_ids = field_of("alarm_ids");
        let odoo_orm::fields::FieldArgs::Many2many { relation, column1, column2, ondelete, .. } = &alarm_ids.args
        else {
            panic!("alarm_ids is not a many2many");
        };
        assert_eq!(relation.as_deref(), Some("calendar_alarm_calendar_event_rel"));
        assert_eq!(column1.as_deref(), Some("calendar_event_id"));
        assert_eq!(column2.as_deref(), Some("calendar_alarm_id"));
        assert_eq!(ondelete.as_deref(), Some("restrict"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = CalendarEvent.methods();
        let names: Vec<&str> = methods.iter().map(|method| method.name).collect();
        assert_eq!(
            names,
            vec![
                "get_state_selections",
                "default_get",
                "_default_partners",
                "_default_start",
                "_default_stop",
                "_default_user_id",
                "_default_access_token",
                "_tz_get",
                "_get_model_selection",
            ]
        );
        for method in &methods {
            assert!(method.flags.model, "{} should be @api.model", method.name);
        }
    }

    // -----------------------------------------------------------------------
    // The model methods on a null-cursor fixture
    // -----------------------------------------------------------------------

    /// What the recording fakes observed, per test database.
    #[derive(Clone, Default)]
    struct Observed {
        default_get_args: Vec<Vec<String>>,
        default_get_contexts: Vec<Object>,
        ir_model_get_ids: Vec<Value>,
        searches: Vec<(String, Value)>,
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

    fn chain(methods: Vec<Method>) -> Arc<MethodChain> {
        Arc::new(MethodChain::from_methods(methods))
    }

    /// The log-access columns the field machinery touches.
    fn log_columns() -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("create_uid", "res.users"),
            FieldDef::datetime("create_date"),
            FieldDef::many2one("write_uid", "res.users"),
            FieldDef::datetime("write_date"),
        ]
    }

    /// The base `default_get` behind the override: records the args and
    /// context, returns the queued defaults.
    fn fake_base_default_get<'a>(
        recs: &'a Records,
        args: &'a [Value],
        _kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> odoo_orm::method::BoxedMethod<'a> {
        Box::pin(async move {
            let mut p = Params::new(args, _kwargs);
            let fields_list: Vec<String> = p.get("fields", Vec::new())?;
            p.done()?;
            let context = recs.env().context().clone();
            record(recs.env().cr().dbname(), |observed| {
                observed.default_get_args.push(fields_list);
                observed.default_get_contexts.push(context);
            });
            Ok(Ret::Value(Value::Object(Object::new())))
        })
    }

    /// `ir.model._get_id(model_name)`: 7.
    fn fake_ir_model_get_id<'a>(
        recs: &'a Records,
        args: &'a [Value],
        _kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> odoo_orm::method::BoxedMethod<'a> {
        Box::pin(async move {
            let model = args.first().cloned().unwrap_or(Value::Bool(false));
            record(recs.env().cr().dbname(), |observed| observed.ir_model_get_ids.push(model));
            Ok(Ret::Value(v!(7)))
        })
    }

    /// `ir.model.search(...)`: records the domain, returns nothing.
    fn fake_ir_model_search<'a>(
        recs: &'a Records,
        args: &'a [Value],
        _kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> odoo_orm::method::BoxedMethod<'a> {
        Box::pin(async move {
            let domain = args.first().cloned().unwrap_or(Value::Bool(false));
            record(recs.env().cr().dbname(), |observed| {
                observed.searches.push(("ir.model".into(), domain))
            });
            Ok(Ret::Records(recs.env().model("ir.model").browse(())))
        })
    }

    /// The fixture registry: `calendar.event` with this unit's methods, a
    /// base `default_get` fake, `ir.model` fakes, and the res.users /
    /// res.partner pair the defaults read.
    fn fixture(db: &'static str) -> Records {
        OBSERVED.lock().unwrap().push((db.to_string(), Observed::default()));
        let mut registry = Registry::init(db, Vec::new());

        let mut class = ModelClass::new("calendar.event", ModelMeta::new("calendar.event"));
        for field in CalendarEvent.fields() {
            class.fields.insert(field.name.clone(), field);
        }
        for field in log_columns() {
            class.fields.insert(field.name.clone(), field);
        }
        class.methods.insert(
            "check_access".into(),
            chain(vec![Method::new("check_access", odoo_orm::models_access::check_access)]),
        );
        class.methods.insert(
            "check_field_access".into(),
            chain(vec![Method::new("check_field_access", odoo_orm::models_fields_access::check_field_access)]),
        );
        for method in CalendarEvent.methods() {
            if method.name == "default_get" {
                class
                    .methods
                    .insert("default_get".into(), chain(vec![method, Method::new("default_get", fake_base_default_get)]));
            } else {
                class.methods.insert(method.name.to_string(), chain(vec![method]));
            }
        }
        registry.set_model("calendar.event", Arc::new(class));

        let mut ir_model = ModelClass::new("ir.model", ModelMeta::new("ir.model"));
        ir_model.fields.insert("id".into(), FieldDef::id());
        ir_model.fields.insert("model".into(), FieldDef::char("model"));
        ir_model.fields.insert("name".into(), FieldDef::char("name"));
        for field in log_columns() {
            ir_model.fields.insert(field.name.clone(), field);
        }
        ir_model.methods.insert(
            "check_access".into(),
            chain(vec![Method::new("check_access", odoo_orm::models_access::check_access)]),
        );
        ir_model.methods.insert(
            "check_field_access".into(),
            chain(vec![Method::new("check_field_access", odoo_orm::models_fields_access::check_field_access)]),
        );
        ir_model.methods.insert("_get_id".into(), chain(vec![Method::new("_get_id", fake_ir_model_get_id)]));
        ir_model.methods.insert("search".into(), chain(vec![Method::new("search", fake_ir_model_search)]));
        registry.set_model("ir.model", Arc::new(ir_model));

        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".into(), FieldDef::id());
        for field in log_columns() { users.fields.insert(field.name.clone(), field); }
        users.fields.insert("partner_id".into(), FieldDef::many2one("partner_id", "res.partner"));
        users.methods.insert(
            "check_access".into(),
            chain(vec![Method::new("check_access", odoo_orm::models_access::check_access)]),
        );
        users.methods.insert(
            "check_field_access".into(),
            chain(vec![Method::new("check_field_access", odoo_orm::models_fields_access::check_field_access)]),
        );
        registry.set_model("res.users", Arc::new(users));

        let mut partners = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        partners.fields.insert("id".into(), FieldDef::id());
        partners.fields.insert("name".into(), FieldDef::char("name"));
        for field in log_columns() {
            partners.fields.insert(field.name.clone(), field);
        }
        partners.methods.insert(
            "check_access".into(),
            chain(vec![Method::new("check_access", odoo_orm::models_access::check_access)]),
        );
        partners.methods.insert(
            "check_field_access".into(),
            chain(vec![Method::new("check_field_access", odoo_orm::models_fields_access::check_field_access)]),
        );
        registry.set_model("res.partner", Arc::new(partners));

        // the comodels of the event's x2many fields: their classes must exist
        // for the inverse-field machinery
        let mut attendees = ModelClass::new("calendar.attendee", ModelMeta::new("calendar.attendee"));
        attendees.fields.insert("id".into(), FieldDef::id());
        attendees.fields.insert("event_id".into(), FieldDef::many2one("event_id", "calendar.event"));
        for field in log_columns() {
            attendees.fields.insert(field.name.clone(), field);
        }
        registry.set_model("calendar.attendee", Arc::new(attendees));

        let mut activities = ModelClass::new("mail.activity", ModelMeta::new("mail.activity"));
        activities.fields.insert("id".into(), FieldDef::id());
        activities
            .fields
            .insert("calendar_event_id".into(), FieldDef::many2one("calendar_event_id", "calendar.event"));
        for field in log_columns() {
            activities.fields.insert(field.name.clone(), field);
        }
        registry.set_model("mail.activity", Arc::new(activities));

        let env = Environment::new(odoo::sql_db::Cursor::null(db), 5, Object::new(), true, Arc::new(registry))
            .expect("fixture environment");
        env.model("calendar.event")
    }

    #[tokio::test]
    async fn test_get_state_selections() {
        let recs = fixture("ce1_state_selections");
        let result = recs.call("get_state_selections", &[], &Object::new()).await.unwrap();
        let Ret::Value(value) = result else { panic!("expected a value") };
        let items = value.as_slice().unwrap();
        assert_eq!(items, &[v!(["accepted", "Yes"]), v!(["declined", "No"]), v!(["tentative", "Maybe"]), v!(["needsAction", "Needs Action"])]);
    }

    #[tokio::test]
    async fn test_default_get_fills_the_linked_document() {
        let recs = fixture("ce1_default_get");

        // the context's default_res_model gets its ir.model id before the
        // super call, and active_model/active_id fill the document fields
        let carrier = recs.with_context(vals! {
            "default_res_model": "crm.lead",
            "active_model": "crm.lead",
            "active_id": 42,
        });
        let result = carrier.call("default_get", &[v!(["res_model_id", "res_id", "show_as"])], &Object::new()).await.unwrap();
        let Ret::Value(defaults) = result else { panic!("expected a dict") };
        let defaults = defaults.as_object().unwrap();
        assert_eq!(defaults.get("res_model_id"), Some(&Value::Int(7)));
        assert_eq!(defaults.get("res_model"), Some(&v!("crm.lead")));
        assert_eq!(defaults.get("res_id"), Some(&Value::Int(42)));

        // the super received the enriched context; Python resolved the model
        // id twice (once for the context, once for the defaults)
        let observed = observed_of("ce1_default_get");
        assert_eq!(observed.default_get_args.len(), 1);
        assert_eq!(
            observed.default_get_contexts[0].get("default_res_model_id"),
            Some(&Value::Int(7))
        );
        assert_eq!(observed.ir_model_get_ids, vec![v!("crm.lead"), v!("crm.lead")]);

        // nothing requested: the super defaults pass through untouched
        let result = recs.call("default_get", &[v!(["name"])], &Object::new()).await.unwrap();
        let Ret::Value(defaults) = result else { panic!("expected a dict") };
        assert!(defaults.as_object().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_default_get_draft_events_show_free() {
        let recs = fixture("ce1_default_get_draft");
        let carrier = recs.with_context(vals! {"default_is_draft": true});
        // the fake base default_get returns nothing, so `is_draft` stays
        // unset: show_as is untouched
        carrier.call("default_get", &[v!(["show_as", "is_draft"])], &Object::new()).await.unwrap();

        // a default of is_draft=True coming from the super defaults makes the
        // event show as free
        let mut registry = Registry::init("ce1_default_get_draft2", Vec::new());
        let mut class = ModelClass::new("calendar.event", ModelMeta::new("calendar.event"));
        for field in CalendarEvent.fields() {
            class.fields.insert(field.name.clone(), field);
        }
        class.methods.insert(
            "default_get".into(),
            chain(vec![
                Method::new("default_get", default_get),
                Method::new("default_get", fake_default_get_draft),
            ]),
        );
        registry.set_model("calendar.event", Arc::new(class));
        let env = Environment::new(odoo::sql_db::Cursor::null("ce1_default_get_draft2"), 5, Object::new(), true, Arc::new(registry))
            .unwrap();
        let result = env
            .model("calendar.event")
            .call("default_get", &[v!(["show_as", "is_draft"])], &Object::new())
            .await
            .unwrap();
        let Ret::Value(defaults) = result else { panic!("expected a dict") };
        assert_eq!(defaults.get("show_as"), Some(&v!("free")));
    }

    /// A base `default_get` returning `is_draft: True` (the super defaults).
    fn fake_default_get_draft<'a>(
        _recs: &'a Records,
        args: &'a [Value],
        _kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> odoo_orm::method::BoxedMethod<'a> {
        Box::pin(async move {
            let mut p = Params::new(args, _kwargs);
            let _fields_list: Vec<String> = p.get("fields", Vec::new())?;
            p.done()?;
            Ok(Ret::Value(Value::Object(vals! {"is_draft": true})))
        })
    }

    #[tokio::test]
    async fn test_default_partners() {
        let recs = fixture("ce1_default_partners");
        // the fixture user (uid 5) is partner 1
        recs.env().user().set("partner_id", Value::Int(1)).await.unwrap();

        // without the res.partner context: only the current user's partner
        let result = recs.call("_default_partners", &[], &Object::new()).await.unwrap();
        let Ret::Records(partners) = result else { panic!("expected a recordset") };
        assert_eq!(partners.ids(), &[Id::Db(1)]);

        // active_model=res.partner with another id adds it
        let carrier = recs.with_context(vals! {"active_model": "res.partner", "active_id": 2});
        let result = carrier.call("_default_partners", &[], &Object::new()).await.unwrap();
        let Ret::Records(partners) = result else { panic!("expected a recordset") };
        assert_eq!(partners.ids(), &[Id::Db(1), Id::Db(2)]);

        // an already-invited partner is not added twice
        let carrier = recs.with_context(vals! {"active_model": "res.partner", "active_id": 1});
        let result = carrier.call("_default_partners", &[], &Object::new()).await.unwrap();
        let Ret::Records(partners) = result else { panic!("expected a recordset") };
        assert_eq!(partners.ids(), &[Id::Db(1)]);

        // a falsy active_id does nothing
        let carrier = recs.with_context(vals! {"active_model": "res.partner", "active_id": 0});
        let result = carrier.call("_default_partners", &[], &Object::new()).await.unwrap();
        let Ret::Records(partners) = result else { panic!("expected a recordset") };
        assert_eq!(partners.ids(), &[Id::Db(1)]);
    }

    #[tokio::test]
    async fn test_default_start_and_stop() {
        let recs = fixture("ce1_default_start");
        // `_default_start` rounds up to the half hour
        let result = recs.call("_default_start", &[], &Object::new()).await.unwrap();
        let Ret::Value(start) = result else { panic!("expected a datetime") };
        let start = start.as_datetime().unwrap();
        use chrono::Timelike;
        assert_eq!(start.second(), 0);
        assert_eq!(start.minute() % 30, 0);
        // `_default_stop` adds the default duration (1 hour from the fake
        // `get_default_duration` of the fixture below is not registered:
        // here the dynamic call must go through)
        let error = recs.call("_default_stop", &[], &Object::new()).await.unwrap_err();
        assert!(error.to_string().contains("get_default_duration"), "{error}");

        // with a `get_default_duration` of 1 hour, stop = start + 1h
        let mut registry = Registry::init("ce1_default_start2", Vec::new());
        let mut class = ModelClass::new("calendar.event", ModelMeta::new("calendar.event"));
        for field in CalendarEvent.fields() {
            class.fields.insert(field.name.clone(), field);
        }
        class.methods.insert("_default_stop".into(), chain(vec![Method::new("_default_stop", _default_stop)]));
        class.methods.insert("_default_start".into(), chain(vec![Method::new("_default_start", _default_start)]));
        class
            .methods
            .insert("get_default_duration".into(), chain(vec![Method::new("get_default_duration", fake_default_duration)]));
        registry.set_model("calendar.event", Arc::new(class));
        let env = Environment::new(odoo::sql_db::Cursor::null("ce1_default_start"), 5, Object::new(), true, Arc::new(registry))
            .unwrap();
        let stop = env.model("calendar.event").call("_default_stop", &[], &Object::new()).await.unwrap();
        let Ret::Value(stop) = stop else { panic!("expected a datetime") };
        let stop = stop.as_datetime().unwrap();
        let start = env.model("calendar.event").call("_default_start", &[], &Object::new()).await.unwrap();
        let Ret::Value(start) = start else { panic!("expected a datetime") };
        let start = start.as_datetime().unwrap();
        assert_eq!(stop - start, chrono::Duration::hours(1));
    }

    /// `get_default_duration(self)` (calendar_event.py:2173, unit 3): the
    /// fixture mirror returns the Python fallback of 1 hour.
    fn fake_default_duration<'a>(
        recs: &'a Records,
        _args: &'a [Value],
        _kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> odoo_orm::method::BoxedMethod<'a> {
        Box::pin(async move {
            let _ = recs;
            Ok(Ret::Value(Value::Int(1)))
        })
    }

    #[tokio::test]
    async fn test_get_model_selection_and_tz_get() {
        let recs = fixture("ce1_model_selection");

        // the search runs with the Python domain and returns no model
        recs.call("_get_model_selection", &[], &Object::new()).await.unwrap();
        let observed = observed_of("ce1_model_selection");
        assert_eq!(observed.searches.len(), 1);
        let domain = observed.searches[0].1.as_slice().unwrap();
        assert_eq!(domain[0], v!(["is_mail_activity", "=", true]));
        assert_eq!(domain[1], v!(["abstract", "=", false]));
        assert_eq!(domain[2], v!(["transient", "=", false]));
        assert_eq!(domain[3], v!(["model", "not in", v!(["ir.cron", "ir.actions.server", "base.automation"])]));

        // `_tz_get` is sorted with the Etc/* entries last (the Python sort key
        // `_` for Etc/*, a stable sort over the alphabetical timezone list)
        let result = recs.call("_tz_get", &[], &Object::new()).await.unwrap();
        let Ret::Value(tzs) = result else { panic!("expected a value") };
        let items = tzs.as_slice().unwrap();
        assert!(!items.is_empty());
        let names: Vec<&str> = items
            .iter()
            .map(|pair| {
                let pair = pair.as_slice().unwrap();
                assert_eq!(pair[0], pair[1], "each entry is (tz, tz)");
                pair[0].as_str().unwrap()
            })
            .collect();
        let (first_etc, _) = names.iter().enumerate().find(|(_, tz)| tz.starts_with("Etc/")).expect("Etc/* entries exist");
        // everything before the first Etc/* is sorted and non-Etc
        let head = &names[..first_etc];
        let mut sorted_head = head.to_vec();
        sorted_head.sort();
        assert_eq!(head, &sorted_head[..]);
        assert!(names[first_etc..].iter().all(|tz| tz.starts_with("Etc/")), "the Etc/* entries sort last");
    }
}
