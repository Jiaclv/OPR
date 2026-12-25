//! Port of `odoo/addons/calendar/models/calendar_event.py` lines 96-1597
//! (unit calendar-mdl-calendar_event_2): the methods of `calendar.event`
//! whose `def` lies between `_onchange_allday` (line 339, the first method
//! after the field definitions) and `_skip_send_mail_status_update` (line
//! 1595). The class head, the fields and the first `@api.model` methods
//! (`get_state_selections`, `default_get`, `_default_partners`, `_default_start`,
//! `_default_stop`, `_get_model_selection`) are the `calendar_event.rs` unit
//! (calendar-mdl-calendar_event); the rest of the file (from
//! `_track_log_get_default_subtype`, line 1599) is the `calendar_event_3.rs`
//! unit.
//!
//! The extension is the pure-`_inherit` part of the class (contract §13): the
//! `ModelDef` declares no field, it only registers the methods. The bodies
//! live in the submodules next to this file: `shared` (the `Value`-boundary
//! plumbing and the pure helpers), `computes` (the compute/search/inverse
//! methods, :338-541), `schedule` (the start/stop/recurrence/videocall-source
//! methods, :543-811), `crud` (create/write/unlink and the privacy masking,
//! :813-1349), `videocall` (the Discuss channel methods and the privacy
//! domains, :1357-1493) and `actions` (the frontend actions and the mailing
//! stubs, :1495-1597).
//!
//! Cross-model calls go through the dynamic `recs.call` convention:
//! `calendar.recurrence` / `calendar.attendee` / `calendar.calendar` belong to
//! other calendar units and the mail / discuss models to other addons, and
//! recordsets cross those calls as ids.

#[path = "calendar_event_2/shared.rs"]
pub mod shared;
#[path = "calendar_event_2/computes.rs"]
pub mod computes;
#[path = "calendar_event_2/schedule.rs"]
pub mod schedule;
#[path = "calendar_event_2/crud.rs"]
pub mod crud;
#[path = "calendar_event_2/videocall.rs"]
pub mod videocall;
#[path = "calendar_event_2/actions.rs"]
pub mod actions;

use std::sync::Arc;

// The unit convention: every file starts with the prelude import. This file
// only describes metadata, so nothing of the prelude is used yet (the
// submodules carry the bodies).
#[allow(unused_imports)]
use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;

/// The `_inherit = ["mail.thread", "mail.activity.mixin"]` extension holding
/// the methods of calendar_event.py:339-1597 (the defining class of
/// `calendar.event` is the `calendar_event.rs` unit).
pub struct CalendarEventMethods;

impl ModelDef for CalendarEventMethods {
    fn module(&self) -> &'static str {
        "calendar"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit` without `_name`: a pure extension of `calendar.event`
        ModelMeta::extending(&["calendar.event"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the fields of the class belong to the defining unit (`calendar_event.rs`)
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // === ONCHANGES AND COMPUTES OF THE CALENDAR / ATTENDEES
            //     (calendar_event.py:338-541, computes.rs) ===
            Method::new("_onchange_allday", computes::_onchange_allday).onchange(&["allday"]),
            Method::new("_compute_calendar_id", computes::_compute_calendar_id).depends(&["user_id"]),
            Method::new("_get_calendar_id_domain", computes::_get_calendar_id_domain),
            // @api.depends_context('uid') @api.depends('user_id')
            Method::new("_compute_calendar_is_displayed", computes::_compute_calendar_is_displayed)
                .depends_context(&["uid"])
                .depends(&["user_id"]),
            Method::new("_compute_should_show_status", computes::_compute_should_show_status)
                .depends(&["attendee_ids"]),
            Method::new("_compute_current_attendee", computes::_compute_current_attendee)
                .depends(&["attendee_ids", "attendee_ids.state"]),
            Method::new("_search_current_attendee", computes::_search_current_attendee),
            Method::new("_compute_alarm_ids", computes::_compute_alarm_ids).depends(&["allday"]),
            Method::new("_compute_attendees_count", computes::_compute_attendees_count)
                .depends(&["attendee_ids", "attendee_ids.state", "partner_ids"]),
            Method::new("_compute_user_can_edit", computes::_compute_user_can_edit)
                .depends(&["partner_ids", "calendar_id"])
                .depends_context(&["uid"]),
            Method::new("_compute_invalid_email_partner_ids", computes::_compute_invalid_email_partner_ids)
                .depends(&["partner_ids"]),
            Method::new("_compute_effective_privacy", computes::_compute_effective_privacy).depends(&[
                "privacy",
                "calendar_id.calendar_default_privacy",
                "user_id.primary_calendar_id.calendar_default_privacy",
            ]),
            Method::new("_search_effective_privacy", computes::_search_effective_privacy),
            Method::new("_compute_privacy_placeholder", computes::_compute_privacy_placeholder)
                .depends(&["effective_privacy"]),
            Method::new("_compute_is_highlighted", computes::_compute_is_highlighted),
            Method::new("_compute_is_organizer_alone", computes::_compute_is_organizer_alone)
                .depends(&["partner_id", "attendee_ids"]),
            Method::new("_compute_display_time", computes::_compute_display_time),
            Method::new("_compute_dates", computes::_compute_dates)
                .depends(&["allday", "start", "stop"]),
            Method::new("_compute_duration", computes::_compute_duration).depends(&["stop", "start"]),
            Method::new("_compute_res_record", computes::_compute_res_record)
                .depends(&["res_model", "res_id"]),
            Method::new("_inverse_res_record", computes::_inverse_res_record),
            // === THE SCHEDULE: STOP / DATES / RECURRENCE / VIDEOCALL SOURCE
            //     (calendar_event.py:543-811, schedule.rs) ===
            Method::new("_compute_stop", schedule::_compute_stop).depends(&["start", "duration"]),
            Method::new("_onchange_date", schedule::_onchange_date).onchange(&["start_date", "stop_date"]),
            Method::new("_inverse_dates", schedule::_inverse_dates),
            Method::new("_check_closing_date", schedule::_check_closing_date)
                .constrains(&["start", "stop", "start_date", "stop_date"]),
            Method::new("_check_organizer_validation_conditions", schedule::_check_organizer_validation_conditions),
            Method::new("_compute_rrule_type_ui", schedule::_compute_rrule_type_ui)
                .depends(&["recurrence_id", "recurrency"]),
            Method::new("_compute_recurrence", schedule::_compute_recurrence)
                .depends(&["recurrence_id", "recurrency", "rrule_type_ui"]),
            Method::new("_compute_display_description", schedule::_compute_display_description)
                .depends(&["description"]),
            Method::new("_compute_google_calendar_url", schedule::_compute_google_calendar_url).depends(&[
                "allday",
                "description",
                "location",
                "name",
                "start",
                "stop",
                "start_date",
                "stop_date",
            ]),
            Method::new("_compute_unavailable_partner_ids", schedule::_compute_unavailable_partner_ids)
                .depends(&["partner_ids", "start", "stop"]),
            Method::new("_compute_videocall_location", schedule::_compute_videocall_location)
                .depends(&["videocall_source", "access_token"]),
            Method::new("_calendar_event_ensure_token", schedule::_calendar_event_ensure_token),
            Method::new("_is_partner_unavailable", schedule::_is_partner_unavailable),
            // @api.model
            Method::new("_set_videocall_location", schedule::_set_videocall_location).model(),
            Method::new("_compute_videocall_source", schedule::_compute_videocall_source)
                .depends(&["videocall_location"]),
            Method::new("_set_discuss_videocall_location", schedule::_set_discuss_videocall_location),
            // @api.model
            Method::new("get_discuss_videocall_location", schedule::get_discuss_videocall_location).model(),
            Method::new("_onchange_name_extract_time", schedule::_onchange_name_extract_time).onchange(&["name"]),
            Method::new("_parse_time_from_title", schedule::_parse_time_from_title),
            // === CRUD (calendar_event.py:813-1349, crud.rs) ===
            // @api.model_create_multi
            Method::new("create", crud::create).create_multi(),
            Method::new("_compute_field_value", crud::_compute_field_value),
            Method::new("_fetch_query", crud::_fetch_query),
            Method::new("write", crud::write),
            Method::new("_check_private_event_conditions", crud::_check_private_event_conditions),
            Method::new("_compute_display_name", crud::_compute_display_name)
                .depends(&["privacy", "user_id"]),
            // @api.model
            Method::new("_read_group", crud::_read_group).model(),
            // @api.model
            Method::new("_read_grouping_sets", crud::_read_grouping_sets).model(),
            Method::new("unlink", crud::unlink),
            Method::new("_unlink_with_sync_and_recurrence_check", crud::_unlink_with_sync_and_recurrence_check),
            Method::new("copy", crud::copy),
            Method::new("action_confirm", crud::action_confirm),
            Method::new("action_open_archive_or_unlink_wizard", crud::action_open_archive_or_unlink_wizard),
            Method::new(
                "_mail_get_operation_for_mail_message_operation",
                crud::_mail_get_operation_for_mail_message_operation,
            ),
            Method::new("_attendees_values", crud::_attendees_values),
            Method::new("_filtered_persistent", crud::_filtered_persistent),
            // === VIDEOCALL CHANNELS AND PRIVACY DOMAINS
            //     (calendar_event.py:1357-1493, videocall.rs) ===
            Method::new("_ensure_videocall_channels", videocall::_ensure_videocall_channels),
            Method::new("_sync_videocall_channels", videocall::_sync_videocall_channels),
            Method::new("_get_videocall_channel_description", videocall::_get_videocall_channel_description),
            Method::new("_create_videocall_channel", videocall::_create_videocall_channel),
            Method::new("_create_videocall_channel_id", videocall::_create_videocall_channel_id),
            Method::new("_get_today_domain", videocall::_get_today_domain),
            Method::new("_get_default_privacy_domain", videocall::_get_default_privacy_domain),
            Method::new("_is_event_over", videocall::_is_event_over),
            Method::new("_before_calendar_cascade_unlink", videocall::_before_calendar_cascade_unlink),
            // === ACTIONS AND MAILING (calendar_event.py:1495-1597, actions.rs) ===
            Method::new("set_discuss_videocall_location", actions::set_discuss_videocall_location),
            Method::new("clear_videocall_location", actions::clear_videocall_location),
            Method::new("action_open_calendar_event", actions::action_open_calendar_event),
            Method::new("action_sendmail", actions::action_sendmail),
            Method::new("action_open_composer", actions::action_open_composer),
            Method::new("action_join_video_call", actions::action_join_video_call),
            Method::new("action_join_meeting", actions::action_join_meeting),
            Method::new("action_mass_deletion", actions::action_mass_deletion),
            Method::new("action_mass_archive", actions::action_mass_archive),
            Method::new("_skip_send_mail_status_update", actions::_skip_send_mail_status_update),
        ]
    }
}

/// The classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(CalendarEventMethods)]
}

#[cfg(test)]
#[path = "calendar_event_2/tests.rs"]
mod tests;
