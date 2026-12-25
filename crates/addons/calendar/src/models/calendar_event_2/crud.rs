//! The CRUD and messaging-bridge methods of `calendar.event`
//! (`calendar_event.py:813-1349`, unit calendar-mdl-calendar_event_2):
//! `create` (with the meeting-activity attachment and the contact-description
//! enrichment), `write` (the recurrence machinery dispatch), `unlink`, `copy`,
//! the private-event masking overrides (`_fetch_query`, `_read_group`,
//! `_read_grouping_sets`, `_compute_display_name`,
//! `_check_private_event_conditions`) and the attendee-command translation.
//!
//! `calendar.recurrence` / `calendar.attendee` / the mail models belong to
//! other units: every call to them is dynamic, and recordsets cross as ids.

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{db_id, domain_value, ids_of_value, opt_id_of_value, rec_ids_value, ret_records, ret_value};

method! {
    /// `create(self, vals_list)` (calendar_event.py:818).
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        // Prevent sending update notification when _inverse_dates is called
        let recs = recs.with_context(vals! {"is_calendar_event_new": true});
        let defaults_value = ret_value(
            recs.browse(())
                .call(
                    "default_get",
                    &[v!(["meeting_activity_ids", "allday", "description", "name", "partner_ids", "res_model_id", "res_id", "start", "user_id"])],
                    &Object::new(),
                )
                .await?,
            "default_get",
        )?;
        let defaults = defaults_value.as_object().cloned().unwrap_or_default();
        // Else bug with quick_create when we are filter on an other user
        let mut vals_list: Vec<Object> = Vec::with_capacity(vals_list_value.len());
        for vals_value in &vals_list_value {
            let vals = vals_value.as_object().cloned().unwrap_or_default();
            let with_default = |vals: &Object, key: &str| -> Value {
                vals.get(key).cloned().unwrap_or_else(|| defaults.get(key).cloned().unwrap_or(Value::Null))
            };
            // when res_id is not defined or vals['res_id'] == 0, fallback on default
            let res_id = match vals.get("res_id") {
                Some(value) if value.is_truthy() => value.clone(),
                _ => defaults.get("res_id").cloned().unwrap_or(Value::Bool(false)),
            };
            let mut merged = vals.clone();
            merged.insert("meeting_activity_ids".into(), with_default(&vals, "meeting_activity_ids"));
            merged.insert("allday".into(), with_default(&vals, "allday"));
            merged.insert("description".into(), with_default(&vals, "description"));
            merged.insert("is_draft".into(), with_default(&vals, "is_draft"));
            merged.insert("name".into(), with_default(&vals, "name"));
            merged.insert("res_id".into(), res_id);
            merged.insert("res_model".into(), with_default(&vals, "res_model"));
            merged.insert("res_model_id".into(), with_default(&vals, "res_model_id"));
            merged.insert("start".into(), with_default(&vals, "start"));
            // Python: `vals.get('user_id', defaults.get('user_id', self.env.user.id))`
            let user_id = vals.get("user_id").cloned().unwrap_or_else(|| {
                defaults.get("user_id").cloned().unwrap_or_else(|| Value::Int(recs.env().uid()))
            });
            merged.insert("user_id".into(), user_id);
            vals_list.push(merged);
        }

        let meeting_activity_types = ret_records(
            recs.env()
                .model("mail.activity.type")
                .call("search", &[v!([v!(["category", "=", "meeting"])])], &Object::new())
                .await?,
            &recs,
            "mail.activity.type.search",
        )?;
        // get list of models ids and filter out None values directly
        let mut model_ids: Vec<i64> = Vec::new();
        for values in &vals_list {
            if let Some(id) = values.get("res_model_id").and_then(Value::as_i64) {
                if id != 0 && !model_ids.contains(&id) {
                    model_ids.push(id);
                }
            }
        }
        let all_models = recs.env().model("ir.model").sudo(true).browse(model_ids);
        // Python: `excluded_models = self._get_activity_excluded_models()`
        // (calendar_event.py:1947, unit calendar-mdl-calendar_event_3)
        let excluded_value =
            ret_value(recs.call("_get_activity_excluded_models", &[], &Object::new()).await?, "_get_activity_excluded_models")?;
        let excluded_models: Vec<String> = excluded_value
            .as_slice()
            .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();

        // if user is creating an event for an activity that already has one, create a second activity
        let mut existing_event = recs.browse(());
        let mut existing_type = recs.env().model("mail.activity.type").browse(());
        let orig_ids = recs.env().context().get("orig_activity_ids").cloned().unwrap_or(Value::Bool(false));
        let orig_activity_ids = recs.env().model("mail.activity").browse(ids_of_value(&orig_ids));
        if orig_activity_ids.len() == 1 {
            existing_event = orig_activity_ids.recs("calendar_event_id").await?;
            let activity_type = orig_activity_ids.recs("activity_type_id").await?;
            if !existing_event.is_empty() && activity_type.get("category").await?.as_str() == Some("meeting") {
                existing_type = activity_type;
            }
        }

        if !meeting_activity_types.is_empty() {
            for values in vals_list.iter_mut() {
                // created from calendar: try to create an activity on the related record
                let has_activities = values.get("meeting_activity_ids").map(Value::is_truthy).unwrap_or(false);
                if has_activities && existing_event.is_empty() {
                    continue;
                }
                let res_model_id = values.get("res_model_id").and_then(Value::as_i64);
                let res_model = match res_model_id {
                    Some(id) => {
                        all_models
                            .filtered(|model| {
                                Box::pin(async move {
                                    Ok(model.id().ok().and_then(|mid| mid.as_i64()) == Some(id))
                                })
                            })
                            .await?
                    }
                    None => all_models.browse(()),
                };
                let res_id = values.get("res_id").cloned().unwrap_or(Value::Bool(false));
                let model_name = if res_model.is_empty() { Value::Bool(false) } else { res_model.get("model").await? };
                let is_mail_activity = if res_model.is_empty() {
                    Value::Bool(false)
                } else {
                    res_model.get("is_mail_activity").await?
                };
                let excluded = excluded_models.iter().any(|name| Some(name.as_str()) == model_name.as_str());
                if res_model.is_empty() || !res_id.is_truthy() || excluded || !is_mail_activity.is_truthy() {
                    continue;
                }

                let mut meeting_activity_type = recs.env().model("mail.activity.type").browse(());
                let existing_type_model = if existing_type.is_empty() {
                    Value::Bool(false)
                } else {
                    existing_type.get("res_model").await?
                };
                if !existing_type.is_empty()
                    && (!existing_type_model.is_truthy() || existing_type_model.as_str() == model_name.as_str())
                {
                    meeting_activity_type = existing_type.clone();
                }
                if meeting_activity_type.is_empty() {
                    meeting_activity_type = meeting_activity_types
                        .filtered(|activity_type| {
                            let model_name = model_name.clone();
                            Box::pin(async move {
                                let activity_model = activity_type.get("res_model").await?;
                                Ok(!activity_model.is_truthy() || activity_model.as_str() == model_name.as_str())
                            })
                        })
                        .await?;
                }
                if meeting_activity_type.is_empty() {
                    continue;
                }

                let mut activity_vals = vals! {
                    "res_model_id": values.get("res_model_id").cloned().unwrap_or(Value::Bool(false)),
                    "res_id": res_id.clone(),
                };
                activity_vals.insert(
                    "activity_type_id".into(),
                    meeting_activity_type.ids().first().map(Id::to_value).unwrap_or(Value::Bool(false)),
                );
                if values.get("description").map(Value::is_truthy).unwrap_or(false) {
                    activity_vals.insert("note".into(), values.get("description").cloned().unwrap_or(Value::Bool(false)));
                }
                let is_draft = values.get("is_draft").map(Value::is_truthy).unwrap_or(false);
                let name_value = values.get("name").cloned().unwrap_or(Value::Bool(false));
                if is_draft && name_value.is_truthy() {
                    activity_vals.insert("summary".into(), Value::from(format!("[Draft] {}", name_value.to_string())));
                } else if is_draft {
                    activity_vals.insert("summary".into(), v!("[Draft]"));
                } else if name_value.is_truthy() {
                    activity_vals.insert("summary".into(), name_value.clone());
                }
                if values.get("start").map(Value::is_truthy).unwrap_or(false) {
                    let start = values.get("start").cloned().unwrap_or(Value::Bool(false));
                    let allday = values.get("allday").cloned().unwrap_or(Value::Bool(false));
                    let deadline = ret_value(
                        recs.call("_get_activity_deadline_from_start", &[start, allday], &Object::new()).await?,
                        "_get_activity_deadline_from_start",
                    )?;
                    activity_vals.insert("date_deadline".into(), deadline);
                }
                if values.get("user_id").map(Value::is_truthy).unwrap_or(false) {
                    activity_vals.insert("user_id".into(), values.get("user_id").cloned().unwrap_or(Value::Bool(false)));
                }
                values.insert("meeting_activity_ids".into(), v!([v!([0, 0, activity_vals])]));
            }
        }

        // Python: `self._set_videocall_location(vals_list)` mutates the dicts;
        // the port's method returns the updated list (see schedule.rs)
        let updated = ret_value(
            recs.call(
                "_set_videocall_location",
                &[Value::from_vec(vals_list.iter().map(|vals| Value::Object(vals.clone())))],
                &Object::new(),
            )
            .await?,
            "_set_videocall_location",
        )?;
        if let Some(items) = updated.as_slice() {
            vals_list = items.iter().filter_map(|value| value.as_object().cloned()).collect();
        }

        // Add commands to create attendees from partners (if present) if no attendee command
        // is already given (coming from Google event for example).
        // Automatically add the current partner when creating an event if there is none (happens when we quickcreate an event)
        let default_partners_ids = match defaults.get("partner_ids") {
            Some(value) if value.is_truthy() => value.clone(),
            _ => {
                let partner_id = recs.env().user().recs("partner_id").await?.id()?;
                v!([v!([4, partner_id.to_value()])])
            }
        };
        let mut with_attendees: Vec<Object> = Vec::with_capacity(vals_list.len());
        for vals in &vals_list {
            if vals.get("attendee_ids").map(Value::is_truthy).unwrap_or(false) {
                with_attendees.push(vals.clone());
            } else {
                let partner_commands = vals.get("partner_ids").cloned().unwrap_or_else(|| default_partners_ids.clone());
                let attendee_ids =
                    ret_value(recs.call("_attendees_values", &[partner_commands], &Object::new()).await?, "_attendees_values")?;
                let mut merged = vals.clone();
                merged.insert("attendee_ids".into(), attendee_ids);
                with_attendees.push(merged);
            }
        }
        vals_list = with_attendees;

        if !recs.env().context().get("skip_contact_description").map(Value::is_truthy).unwrap_or(false) {
            // Add organizer and first partner details to event description
            let mut organizer_ids: Vec<i64> = Vec::new();
            let mut all_partner_ids: Vec<i64> = Vec::new();
            let mut vals_partner_list: Vec<Vec<i64>> = Vec::with_capacity(vals_list.len());
            for vals in &vals_list {
                if let Some(user_id) = vals.get("user_id").and_then(Value::as_i64) {
                    if !organizer_ids.contains(&user_id) {
                        organizer_ids.push(user_id);
                    }
                }
                // attendee_ids structure = [[2, partner_id_to_remove], [0, 0, {'partner_id': partner_id_to_add}], ...]
                let mut partner_ids_from_attendees: Vec<i64> = Vec::new();
                if let Some(commands) = vals.get("attendee_ids").and_then(Value::as_slice) {
                    for command in commands {
                        let Some(items) = command.as_slice() else { continue };
                        if items.len() <= 2 {
                            continue;
                        }
                        if let Some(partner_vals) = items[2].as_object() {
                            if let Some(partner_id) = partner_vals.get("partner_id").and_then(Value::as_i64) {
                                if !partner_ids_from_attendees.contains(&partner_id) {
                                    partner_ids_from_attendees.push(partner_id);
                                }
                            }
                        }
                    }
                }
                for partner_id in &partner_ids_from_attendees {
                    if !all_partner_ids.contains(partner_id) {
                        all_partner_ids.push(*partner_id);
                    }
                }
                vals_partner_list.push(partner_ids_from_attendees);
            }
            let organizers = recs.env().model("res.users").browse(organizer_ids);
            let partners = recs.env().model("res.partner").browse(all_partner_ids);
            for (vals, vals_partner_ids) in vals_list.iter_mut().zip(vals_partner_list.iter()) {
                let organizer = match vals.get("user_id").and_then(Value::as_i64) {
                    Some(user_id) => organizers.browse(Id::Db(user_id)),
                    None => organizers.browse(()),
                };
                let contact_partners = partners.browse(vals_partner_ids.clone());
                let contact_description = ret_value(
                    recs.call(
                        "_get_contact_details_description",
                        &[rec_ids_value(&organizer)?, rec_ids_value(&contact_partners)?],
                        &Object::new(),
                    )
                    .await?,
                    "_get_contact_details_description",
                )?;
                if !odoo_tools::mail::is_html_empty(contact_description.as_str()) {
                    let description = vals.get("description").cloned().unwrap_or(Value::Bool(false));
                    let base_description = if !odoo_tools::mail::is_html_empty(description.as_str()) {
                        format!("{}<br/>", description.to_string())
                    } else {
                        String::new()
                    };
                    vals.insert(
                        "description".into(),
                        Value::from(format!("<div>{}{}</div>", base_description, contact_description.to_string())),
                    );
                }
            }
        }

        // Python: `recurrence_fields = self._get_recurrent_fields()` (unit
        // calendar-mdl-calendar_event_3); a set of field names crossing as an
        // array of strings
        let recurrence_fields_value =
            ret_value(recs.call("_get_recurrent_fields", &[], &Object::new()).await?, "_get_recurrent_fields")?;
        let recurrence_fields: Vec<String> = recurrence_fields_value
            .as_slice()
            .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        let is_recurring = |vals: &Object| vals.get("recurrency").map(Value::is_truthy).unwrap_or(false);
        let other_vals: Vec<&Object> = vals_list.iter().filter(|vals| !is_recurring(vals)).collect();
        let recurring_vals: Vec<&Object> = vals_list.iter().filter(|vals| is_recurring(vals)).collect();

        // Python: `events = super().create(other_vals)`
        let other_arg = Value::from_vec(other_vals.iter().map(|vals| Value::Object((*vals).clone())));
        let mut events = match cx.call_super(&recs, &[other_arg], kwargs).await? {
            Ret::Records(events) => events,
            _ => recs.browse(()),
        };

        // Python: `for vals in recurring_vals: vals.setdefault('follow_recurrence', True)`
        let recurring_arg = Value::from_vec(recurring_vals.iter().map(|vals| {
            let mut vals = (*vals).clone();
            vals.entry("follow_recurrence".to_string()).or_insert(Value::Bool(true));
            Value::Object(vals)
        }));
        let recurring_events = match cx.call_super(&recs, &[recurring_arg], kwargs).await? {
            Ret::Records(events) => events,
            _ => recs.browse(()),
        };
        events = events.concat_one(&recurring_events)?;

        for (event, vals) in recurring_events.iter().zip(recurring_vals.iter()) {
            let mut recurrence_values = Object::new();
            for field in &recurrence_fields {
                if let Some(value) = vals.get(field) {
                    recurrence_values.insert(field.clone(), value.clone());
                }
            }
            if vals.get("recurrency").map(Value::is_truthy).unwrap_or(false) {
                // Python: `event.with_context(skip_contact_description=True)._apply_recurrence_values(...)`
                // (calendar_event.py:1714, unit calendar-mdl-calendar_event_3)
                let detached_events = ret_records(
                    event
                        .with_context(vals! {"skip_contact_description": true})
                        .call("_apply_recurrence_values", &[Value::Object(recurrence_values)], &Object::new())
                        .await?,
                    &recs,
                    "_apply_recurrence_values",
                )?;
                detached_events.set("active", false).await?;
            }
        }

        // Python: `events.attendee_ids._send_invitation_emails()`
        events.recs("attendee_ids").await?.call("_send_invitation_emails", &[], &Object::new()).await?;
        // Python: `events._ensure_videocall_channels()`
        events.call("_ensure_videocall_channels", &[], &Object::new()).await?;

        // update activities based on calendar event data, unless already prepared
        // above manually. Heuristic: a new command (0, 0, vals) is considered as
        // complete
        let mut to_sync_ids: Vec<Id> = Vec::new();
        for (event, event_values) in events.iter().zip(vals_list.iter()) {
            let commands = event_values.get("meeting_activity_ids").cloned().unwrap_or(Value::Bool(false));
            let any_non_create = commands
                .as_slice()
                .map(|items| {
                    items
                        .iter()
                        .any(|command| command.idx(0).map(|op| !op.py_eq(&v!(0))).unwrap_or(false))
                })
                .unwrap_or(false);
            if any_non_create {
                to_sync_ids.push(event.id()?);
            }
        }
        let to_sync_activities = recs.browse(to_sync_ids);
        let mut fields: Vec<String> = Vec::new();
        for vals in &vals_list {
            for (key, _) in vals {
                if !fields.contains(key) {
                    fields.push(key.clone());
                }
            }
        }
        to_sync_activities
            .call(
                "_sync_activities",
                &[],
                &vals! {"fields": Value::from_vec(fields.iter().map(|field| v!(field.as_str())))},
            )
            .await?;

        if !recs.env().context().get("dont_notify").map(Value::is_truthy).unwrap_or(false) {
            let mut alarm_ids: Vec<Id> = Vec::new();
            for (event, values) in events.iter().zip(vals_list.iter()) {
                if values.get("allday").map(Value::is_truthy).unwrap_or(false) {
                    // All day events will trigger the _inverse_date method which will create the trigger.
                    continue;
                }
                alarm_ids.push(event.id()?);
            }
            let alarm_events = recs.browse(alarm_ids);
            // Python: `recurring_events = alarm_events.filtered('recurrence_id')`
            let recurring_events = alarm_events.filtered_field("recurrence_id").await?;
            recurring_events.recs("recurrence_id").await?.call("_setup_alarms", &[], &Object::new()).await?;
            alarm_events.difference(&recurring_events)?.call("_setup_alarms", &[], &Object::new()).await?;
        }
        Ok(Ret::Records(events.with_context(vals! {"is_calendar_event_new": false})))
    }
}

method! {
    /// `_compute_field_value(self, field)` (calendar_event.py:977) — ``field``
    /// is the field *name* (a `FieldDef` cannot travel in a `Value`).
    pub async fn _compute_field_value(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field", String::new())?;
        p.done()?;
        let field = recs.class().get_field(&field_name)?;
        if field.compute_sudo == Some(true) {
            return cx
                .call_super(&recs.with_context(vals! {"prefetch_fields": false}), args, kwargs)
                .await;
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_fetch_query(self, query, fields)` (calendar_event.py:982): mask the
    /// private fields of the events the user may only see as 'Busy'.
    ///
    /// The registered form cannot run: the `Query` and the `FieldDef` objects
    /// cannot travel through `call()` (the ORM invokes the inherent
    /// `Records::_fetch_query` and does not dispatch `_fetch_query` overrides
    /// through the chain), so the Python body stays a todo until the ORM
    /// grows a hook for addon-side masking of fetched records.
    pub async fn _fetch_query(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _query: Value = p.get("query", Value::Null)?;
        let _fields: Vec<Value> = p.get("fields", Vec::new())?;
        p.done()?;
        let _ = recs;
        todo!(
            "TODO(port): calendar_event.py:982 the port's ORM calls the inherent Records::_fetch_query and never dispatches _fetch_query overrides through the method chain"
        )
    }
}

method! {
    /// `write(self, vals)` (calendar_event.py:1008).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        if recs.is_empty() {
            return cx.call_super(recs, args, kwargs).await;
        }

        let mut values = vals.clone();
        let mut detached_events = recs.browse(());
        let recurrence_update_setting = values.shift_remove("recurrence_update");
        let setting = recurrence_update_setting.as_ref().and_then(Value::as_str).map(str::to_string);
        let recurrence = recs.recs("recurrence_id").await?;
        let update_recurrence = matches!(setting.as_deref(), Some("all_events") | Some("future_events"))
            && recs.len() == 1
            && !recurrence.is_empty();
        let break_recurrence = matches!(values.get("recurrency"), Some(Value::Bool(false)));

        // Python: `if any(vals in self._get_recurrent_fields() for vals in values)
        //          and not (update_recurrence or values.get('recurrency'))`
        let recurrence_fields = recurrent_fields(recs).await?;
        let touches_recurrence = values.keys().any(|key| recurrence_fields.iter().any(|field| field == key));
        if touches_recurrence && !(update_recurrence || values.get("recurrency").map(Value::is_truthy).unwrap_or(false)) {
            return Err(OdooError::user("Unable to save the recurrence with \"This Event\""));
        }

        if values.len() == 1 && values.contains_key("videocall_channel_id") {
            // Attaching the Discuss channel of a meeting is no business change: it must not go
            // through the recurrence machinery below, which would recreate the occurrences from
            // the base event and hence give them all the same videocall link.
            return cx.call_super(recs, &[Value::Object(values)], kwargs).await;
        }

        let mut update_alarms = false;
        let mut update_time = false;
        // Python: `self._set_videocall_location([values])` mutates the dict;
        // the port's method returns the updated list (see schedule.rs)
        let updated = ret_value(
            recs.call("_set_videocall_location", &[Value::from_vec([Value::Object(values.clone())])], &Object::new()).await?,
            "_set_videocall_location",
        )?;
        if let Some(object) = updated.as_slice().and_then(|items| items.first()).and_then(Value::as_object) {
            values = object.clone();
        }

        if values.get("partner_ids").map(Value::is_truthy).unwrap_or(false) {
            let mut partner_commands = values.get("partner_ids").cloned().unwrap_or(Value::Bool(false));
            // a plain list of ids stands for a `Command.set`, as `_attendees_values` assumes too
            let first_is_int = partner_commands
                .as_slice()
                .and_then(|items| items.first())
                .map(Value::is_number)
                .unwrap_or(false);
            if first_is_int {
                partner_commands = v!([v!([6, 0, partner_commands])]);
            }
            let attendee_ids =
                ret_value(recs.call("_attendees_values", &[partner_commands.clone()], &Object::new()).await?, "_attendees_values")?;
            values.insert("partner_ids".into(), partner_commands.clone());
            values.insert("attendee_ids".into(), attendee_ids);
            update_alarms = true;
            let videocall_channel = recs.recs("videocall_channel_id").await?;
            if !videocall_channel.is_empty() {
                // only the partners joining the meeting: those already on it are already members
                // of its channel, and adding them a second time breaks on the member unicity
                let current_partner_ids: Vec<i64> = recs
                    .recs("partner_ids")
                    .await?
                    .ids()
                    .iter()
                    .filter_map(Id::as_i64)
                    .collect();
                let mut new_partner_ids: Vec<i64> = Vec::new();
                if let Some(commands) = partner_commands.as_slice() {
                    for command in commands {
                        let Some(items) = command.as_slice() else { continue };
                        match items.first().and_then(Value::as_i64) {
                            // Python: `command[0] == Command.LINK and command[1] not in self.partner_ids.ids`
                            Some(4) => {
                                if let Some(id) = items.get(1).and_then(Value::as_i64) {
                                    if !current_partner_ids.contains(&id) && !new_partner_ids.contains(&id) {
                                        new_partner_ids.push(id);
                                    }
                                }
                            }
                            // Python: `command[0] == Command.SET`
                            Some(6) => {
                                for id in items.get(2).map(ids_of_value).unwrap_or_default() {
                                    if !current_partner_ids.contains(&id) && !new_partner_ids.contains(&id) {
                                        new_partner_ids.push(id);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                let members = recs.env().model("res.partner").browse(new_partner_ids);
                videocall_channel
                    .call("_add_members", &[], &vals! {"partners": rec_ids_value(&members)?})
                    .await?;
            }
        }

        // Python: `time_fields = self.env['calendar.event']._get_time_fields()`
        // (calendar_event.py:2154, unit calendar-mdl-calendar_event_3)
        let time_fields_value = ret_value(
            recs.env().model("calendar.event").call("_get_time_fields", &[], &Object::new()).await?,
            "_get_time_fields",
        )?;
        let time_fields: Vec<String> = time_fields_value
            .as_slice()
            .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        let touches_time = time_fields.iter().any(|field| values.get(field).map(Value::is_truthy).unwrap_or(false));
        if touches_time {
            update_alarms = true;
            update_time = true;
        }
        if values.contains_key("alarm_ids") {
            update_alarms = true;
        }

        let is_single = recs.len() == 1;
        if (setting.is_none() || (setting.as_deref() == Some("self_only") && is_single))
            && !values.contains_key("follow_recurrence")
        {
            let any_time = time_fields.iter().any(|field| values.contains_key(field));
            if any_time {
                values.insert("follow_recurrence".into(), Value::Bool(false));
            }
        }

        let previous_attendees = recs.recs("attendee_ids").await?;

        // Python: `recurrence_values = {field: values.pop(field) for field in
        //          self._get_recurrent_fields() if field in values}`
        let mut recurrence_values = Object::new();
        for field in &recurrence_fields {
            if let Some(value) = values.shift_remove(field) {
                recurrence_values.insert(field.clone(), value);
            }
        }
        // Python: `future_edge_case = recurrence_update_setting == 'future_events' and self == self.recurrence_id.base_event_id`
        let base_event = if recurrence.is_empty() { recurrence.clone() } else { recurrence.recs("base_event_id").await? };
        let future_edge_case = setting.as_deref() == Some("future_events") && *recs == base_event;
        if update_recurrence {
            if break_recurrence {
                // Update this event
                // Python: `self._break_recurrence(future=...)` (calendar_event.py:1762, unit 3)
                let detached = ret_records(
                    recs.call("_break_recurrence", &[], &vals! {"future": setting.as_deref() == Some("future_events")}).await?,
                    recs,
                    "_break_recurrence",
                )?;
                detached_events = detached_events.union_one(&detached)?;
            } else {
                let mut time_values = Object::new();
                for field in &time_fields {
                    if let Some(value) = values.shift_remove(field) {
                        time_values.insert(field.clone(), value);
                    }
                }
                if values.contains_key("access_token") {
                    values.shift_remove("access_token"); // prevents copying access_token to other events in recurrency
                }
                if setting.as_deref() == Some("all_events") || future_edge_case {
                    // Update all events: we create a new reccurrence and dismiss the existing events
                    // Python: `self._rewrite_recurrence(...)` (calendar_event.py:1875, unit 3)
                    recs
                        .call(
                            "_rewrite_recurrence",
                            &[Value::Object(values.clone()), Value::Object(time_values), Value::Object(recurrence_values.clone())],
                            &Object::new(),
                        )
                        .await?;
                } else {
                    // Update future events: trim recurrence, delete remaining events except base event and recreate it
                    // All the recurrent events processing is done within the following method
                    // Python: `self._update_future_events(...)` (calendar_event.py:1835, unit 3)
                    recs
                        .call(
                            "_update_future_events",
                            &[Value::Object(values.clone()), Value::Object(time_values), Value::Object(recurrence_values.clone())],
                            &Object::new(),
                        )
                        .await?;
                }
            }
        } else {
            cx.call_super(recs, &[Value::Object(values.clone())], kwargs).await?;
            recs.call(
                "_sync_activities",
                &[],
                &vals! {"fields": Value::from_vec(values.keys().map(|key| v!(key.as_str())))},
            )
            .await?;
        }

        // We reapply recurrence for future events and when we add a rrule and 'recurrency' == True on the event
        if !matches!(setting.as_deref(), Some("self_only") | Some("all_events")) && !future_edge_case && !break_recurrence {
            let detached = ret_records(
                recs
                    .call(
                        "_apply_recurrence_values",
                        &[Value::Object(recurrence_values.clone())],
                        &vals! {"future": setting.as_deref() == Some("future_events")},
                    )
                    .await?,
                recs,
                "_apply_recurrence_values",
            )?;
            detached_events = detached_events.union_one(&detached)?;
        }

        // Python: `(detached_events & self).active = False`
        detached_events.intersect(recs)?.set("active", false).await?;
        // Python: `(detached_events - self).with_context(archive_on_error=True).unlink()`
        detached_events
            .difference(recs)?
            .with_context(vals! {"archive_on_error": true})
            .call("unlink", &[], &Object::new())
            .await?;

        // Notify attendees if there is an alarm on the modified event, or if there was an alarm
        // that has just been removed, as it might have changed their next event notification
        let dont_notify = recs.env().context().get("dont_notify").map(Value::is_truthy).unwrap_or(false);
        if !dont_notify && update_alarms {
            recs.recs("recurrence_id").await?.call("_setup_alarms", &[], &vals! {"recurrence_update": true}).await?;
            if recs.recs("recurrence_id").await?.is_empty() {
                recs.call("_setup_alarms", &[], &Object::new()).await?;
            }
        }
        // Python: `self.filtered(lambda ev: ev.user_id and ev.user_id != self.env.user)`
        let env_user = recs.env().user();
        let attendee_update_events = recs
            .filtered(|event| {
                let env_user = env_user.clone();
                Box::pin(async move {
                    let user_id = event.recs("user_id").await?;
                    Ok(!user_id.is_empty() && user_id != env_user)
                })
            })
            .await?;
        if update_time && !attendee_update_events.is_empty() {
            // Another user update the event time fields. It should not be auto accepted for the organizer.
            // This prevent weird behavior when a user modified future events time fields and
            // the base event of a recurrence is accepted by the organizer but not the following events
            let organizer_partner = recs.recs("user_id").await?.recs("partner_id").await?;
            attendee_update_events
                .recs("attendee_ids")
                .await?
                .filtered(|attendee| {
                    let organizer_partner = organizer_partner.clone();
                    Box::pin(async move {
                        let partner = attendee.recs("partner_id").await?;
                        Ok(partner == organizer_partner)
                    })
                })
                .await?
                .call("write", &[vals! {"state": "needsAction"}.into()], &Object::new())
                .await?;
        }

        // Python: `current_attendees = self.filtered('active').attendee_ids`
        let current_attendees = recs.filtered_field("active").await?.recs("attendee_ids").await?;
        let skip_attendee_notification =
            recs.env().context().get("skip_attendee_notification").map(Value::is_truthy).unwrap_or(false);
        // Python: `self._get_new_invited_attendees(...)` (calendar_event.py:2074, unit 3)
        let invited_attendees = ret_records(
            recs.call(
                "_get_new_invited_attendees",
                &[rec_ids_value(&current_attendees)?, rec_ids_value(&previous_attendees)?, Value::Object(vals)],
                &Object::new(),
            )
            .await?,
            recs,
            "_get_new_invited_attendees",
        )?;
        if !skip_attendee_notification && !invited_attendees.is_empty() {
            invited_attendees.call("_send_invitation_emails", &[], &Object::new()).await?;
        }
        let is_new = recs.env().context().get("is_calendar_event_new").map(Value::is_truthy).unwrap_or(false);
        if !skip_attendee_notification && !is_new && values.contains_key("start") {
            // Python: `start_date = fields.Datetime.to_datetime(values.get('start'))`
            let start_value = values.get("start").cloned().unwrap_or(Value::Bool(false));
            let start_date = odoo_orm::fields_temporal::datetime_to_datetime(&start_value)?;
            // Only notify on future events
            if let Some(start_date) = start_date {
                if start_date >= odoo_orm::fields_temporal::datetime_now() {
                    let template = recs.env().ref_("calendar.calendar_template_meeting_changedate", false).await?;
                    let template_value = match &template {
                        Some(template) => rec_ids_value(template)?,
                        None => Value::Bool(false),
                    };
                    current_attendees
                        .intersect(&previous_attendees)?
                        .with_context(vals! {"calendar_template_ignore_recurrence": !update_recurrence})
                        .call("_notify_attendees", &[template_value], &vals! {"force_send": true})
                        .await?;
                }
            }
        }

        // Python: `if 'videocall_location' in values or values.get('is_draft') is False or update_time:`
        if values.contains_key("videocall_location")
            || matches!(values.get("is_draft"), Some(Value::Bool(false)))
            || update_time
        {
            recs.call("_ensure_videocall_channels", &[], &Object::new()).await?;
        }
        if values.contains_key("name") || update_time {
            recs.call("_sync_videocall_channels", &[], &Object::new()).await?;
        }

        // Change base event when the main base event is archived. If it isn't done when trying to modify
        // all events of the recurrence an error can be thrown or all the recurrence can be deleted.
        if matches!(values.get("active"), Some(Value::Bool(false))) {
            let recurrences = ret_records(
                recs.env()
                    .model("calendar.recurrence")
                    .call("search", &[v!([v!(["base_event_id", "in", rec_ids_value(recs)?])])], &Object::new())
                    .await?,
                recs,
                "calendar.recurrence.search",
            )?;
            recurrences.call("_select_new_base_event", &[], &Object::new()).await?;
        }

        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_check_private_event_conditions(self)` (calendar_event.py:1132):
    /// returning True if the event should be considered private and False
    /// otherwise. This check is used so that we can fetch private events and
    /// display 'Busy' slots in the calendar, without compromising any of the
    /// private fields (see usage in _fetch_query). These conditions should be
    /// kept in sync with the conditions defined by the calendar_event_rule_private
    /// ACL rule.
    pub async fn _check_private_event_conditions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let effective_privacy = recs.get("effective_privacy").await?;
        if effective_privacy.as_str() == Some("public") {
            return Ok(Ret::Value(v!(false)));
        }
        // Confidential events are only visible to internal users
        let is_internal = ret_value(
            recs.env().user().call("_is_internal", &[], &Object::new()).await?,
            "res.users._is_internal",
        )?
        .is_truthy();
        if effective_privacy.as_str() == Some("confidential") && is_internal {
            return Ok(Ret::Value(v!(false)));
        }
        // Organizer, attendees, and event creator should be able to access the event
        let user_id = recs.get("user_id").await?;
        if opt_id_of_value(&user_id) == Some(recs.env().uid()) {
            return Ok(Ret::Value(v!(false)));
        }
        let env_user = recs.env().user();
        let create_uid = recs.recs("create_uid").await?;
        if !create_uid.is_empty() && create_uid == env_user {
            return Ok(Ret::Value(v!(false)));
        }
        let env_user_partner = env_user.recs("partner_id").await?;
        let partners = recs.recs("partner_ids").await?;
        if let Some(partner_id) = env_user_partner.ids().first() {
            if partners.ids().contains(partner_id) {
                return Ok(Ret::Value(v!(false)));
            }
        }
        // The calendar owner has access to all events in their calednar [sic]
        let calendar = recs.recs("calendar_id").await?;
        if !calendar.is_empty() && calendar.get("user_access_role").await?.as_str() == Some("owner") {
            return Ok(Ret::Value(v!(false)));
        }
        // Events marked as members_only should be shown to all members of the calendar
        if effective_privacy.as_str() == Some("members_only") {
            let role = if calendar.is_empty() { Value::Bool(false) } else { calendar.get("user_access_role").await? };
            let user_has_calendar_access =
                !calendar.is_empty() && matches!(role.as_str(), Some("owner") | Some("writer"));
            return Ok(Ret::Value(Value::from(!user_has_calendar_access)));
        }
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_compute_display_name(self)` (calendar_event.py:1164): hide private
    /// events' name for events which don't belong to the current user.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let hidden = recs
            .filtered(|event| {
                Box::pin(async move {
                    let ret = event.call("_check_private_event_conditions", &[], &Object::new()).await?;
                    Ok(ret_value(ret, "_check_private_event_conditions")?.is_truthy())
                })
            })
            .await?;
        hidden.set("display_name", "Busy").await?;
        // Python: `super(CalendarEvent, self - hidden)._compute_display_name()`
        cx.call_super(&recs.difference(&hidden)?, args, kwargs).await
    }
}

method! {
    /// `_read_group(self, domain, groupby=(), aggregates=(), having=(),
    /// offset=0, limit=None, order=None)` (calendar_event.py:1171).
    pub async fn _read_group(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", Value::from_vec(std::iter::empty::<Value>()))?;
        let groupby: Vec<String> = p.get("groupby", Vec::new())?;
        let aggregates: Vec<String> = p.get("aggregates", Vec::new())?;
        let having: Vec<Value> = p.get("having", Vec::new())?;
        let _offset: i64 = p.get("offset", 0)?;
        let _limit: Option<i64> = p.opt("limit")?;
        let _order: Option<String> = p.opt("order")?;
        p.done()?;
        let mut fnames: Vec<String> = Vec::new();
        for spec in groupby.iter().chain(aggregates.iter()) {
            let name = spec.split(':').next().unwrap_or("").to_string();
            if !fnames.contains(&name) {
                fnames.push(name);
            }
        }
        for condition in &having {
            if let Some(items) = condition.as_slice() {
                if let Some(name) = items.first().and_then(Value::as_str) {
                    if !fnames.contains(&name.to_string()) {
                        fnames.push(name.to_string());
                    }
                }
            }
        }
        let mut domain = domain;
        if let Some(merged) = restrict_to_public_fields(recs, &fnames, &domain).await? {
            domain = merged;
        }
        // call the super with the (possibly narrowed) domain, in the same
        // position the caller used (keyword or first positional)
        let (mut super_args, mut super_kwargs) = (args.to_vec(), kwargs.clone());
        if super_kwargs.contains_key("domain") {
            super_kwargs.insert("domain".into(), domain);
        } else if super_args.is_empty() {
            super_args.push(domain);
        } else {
            super_args[0] = domain;
        }
        cx.call_super(recs, &super_args, &super_kwargs).await
    }
}

method! {
    /// `_read_grouping_sets(self, domain, grouping_sets, aggregates=(),
    /// order=None)` (calendar_event.py:1185).
    pub async fn _read_grouping_sets(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", Value::from_vec(std::iter::empty::<Value>()))?;
        let grouping_sets: Vec<Value> = p.get("grouping_sets", Vec::new())?;
        let aggregates: Vec<String> = p.get("aggregates", Vec::new())?;
        let _order: Option<String> = p.opt("order")?;
        p.done()?;
        let mut fnames: Vec<String> = Vec::new();
        let push_fname = |fnames: &mut Vec<String>, spec: &str| {
            let name = spec.split(':').next().unwrap_or("").to_string();
            if !fnames.contains(&name) {
                fnames.push(name);
            }
        };
        for set in &grouping_sets {
            for spec in set.as_slice().unwrap_or(&[]).iter().filter_map(Value::as_str) {
                push_fname(&mut fnames, spec);
            }
        }
        for spec in &aggregates {
            push_fname(&mut fnames, spec);
        }
        let mut domain = domain;
        if let Some(merged) = restrict_to_public_fields(recs, &fnames, &domain).await? {
            domain = merged;
        }
        let (mut super_args, mut super_kwargs) = (args.to_vec(), kwargs.clone());
        if super_kwargs.contains_key("domain") {
            super_kwargs.insert("domain".into(), domain);
        } else if super_args.is_empty() {
            super_args.push(domain);
        } else {
            super_args[0] = domain;
        }
        cx.call_super(recs, &super_args, &super_kwargs).await
    }
}

/// The shared tail of `_read_group` / `_read_grouping_sets`: merge the default
/// privacy domain into ``domain`` when a non-public field is grouped on and
/// the environment is not superuser (Python: `Domain.AND([domain,
/// self._get_default_privacy_domain()])`). `None` when the domain is kept.
async fn restrict_to_public_fields(recs: &Records, fnames: &[String], domain: &Value) -> OdooResult<Option<Value>> {
    if recs.env().su() {
        return Ok(None);
    }
    // Python: `self._get_public_fields()` (calendar_event.py:2163, unit 3)
    let public_value = ret_value(recs.call("_get_public_fields", &[], &Object::new()).await?, "_get_public_fields")?;
    let public: Vec<String> = public_value
        .as_slice()
        .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    if !fnames.iter().any(|name| !public.contains(name)) {
        return Ok(None);
    }
    let privacy_domain =
        ret_value(recs.call("_get_default_privacy_domain", &[], &Object::new()).await?, "_get_default_privacy_domain")?;
    let merged = Domain::and_all([Domain::new(domain)?, Domain::new(&privacy_domain)?]);
    Ok(Some(domain_value(&merged)))
}

method! {
    /// `unlink(self)` (calendar_event.py:1197).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.is_empty() {
            return cx.call_super(recs, args, kwargs).await;
        }

        // Get concerned attendees to notify them if there is an alarm on the unlinked events,
        // as it might have changed their next event notification
        // Python: `self.filtered_domain([('alarm_ids', '!=', False)])`
        let events = recs
            .filtered_domain(&Domain::new(&v!([v!(["alarm_ids", "!=", false])]))?)
            .await?;
        let event_partner_ids = events.recs("partner_ids").await?;
        let partner_ids = Value::from_vec(event_partner_ids.ids().iter().map(Id::to_value));

        // don't forget to update recurrences if there are some base events in the set to unlink,
        // but after having removed the events ;-)
        let mut event_ids: Vec<Value> = Vec::with_capacity(recs.len());
        for event in recs.iter() {
            event_ids.push(Value::Int(db_id(&event.id()?)?));
        }
        let recurrences = ret_records(
            recs.env()
                .model("calendar.recurrence")
                .call("search", &[v!([v!(["base_event_id", "in", Value::from_vec(event_ids)])])], &Object::new())
                .await?,
            recs,
            "calendar.recurrence.search",
        )?;
        let videocall_channels = recs.recs("videocall_channel_id").await?;

        let result = cx.call_super(recs, args, kwargs).await?;

        if !recurrences.is_empty() {
            recurrences.call("_select_new_base_event", &[], &Object::new()).await?;
        }
        videocall_channels.call("_unlink_orphan_meeting_channels", &[], &Object::new()).await?;

        // Notify the concerned attendees (must be done after removing the events)
        recs.env()
            .model("calendar.alarm_manager")
            .call("_notify_next_alarm", &[partner_ids], &Object::new())
            .await?;
        Ok(result)
    }
}

method! {
    /// `_unlink_with_sync_and_recurrence_check(self, recurrence_choice=None)`
    /// (calendar_event.py:1223).
    pub async fn _unlink_with_sync_and_recurrence_check(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let recurrence_choice: Value = p.opt("recurrence_choice")?.unwrap_or(Value::Bool(false));
        p.done()?;
        if recs.len() == 1 && recs.get("recurrency").await?.is_truthy() && recurrence_choice.is_truthy() {
            let user_id = recs.recs("user_id").await?;
            let has_sync = ret_value(
                user_id.call("_has_any_active_synchronization", &[], &Object::new()).await?,
                "res.users._has_any_active_synchronization",
            )?
            .is_truthy();
            if has_sync {
                return recs.call("action_mass_archive", &[recurrence_choice], &Object::new()).await;
            }
            return recs.call("action_mass_deletion", &[recurrence_choice], &Object::new()).await;
        }
        recs.call("unlink", &[], &Object::new()).await
    }
}

method! {
    /// `copy(self, default=None)` (calendar_event.py:1230): when an event is
    /// copied, the attendees should be recreated to avoid sharing the same
    /// attendee records between copies.
    pub async fn copy(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default: Option<Object> = p.opt("default")?;
        p.done()?;
        let mut default = default.unwrap_or_default();
        // We need to make sure that the attendee_ids are recreated with new ids to avoid sharing attendees between events
        // The copy should not have the same attendee status than the original event
        default.insert("partner_ids".into(), v!([v!([6, 0, v!([])])]));
        default.insert("attendee_ids".into(), v!([v!([6, 0, v!([])])]));
        let recs = recs.with_context(vals! {"skip_contact_description": true});
        let new_events = ret_records(
            cx.call_super(&recs, &[Value::Object(default)], kwargs).await?,
            &recs,
            "copy",
        )?;
        for (old_event, new_event) in recs.iter().zip(new_events.iter()) {
            let old_partner_ids = old_event.recs("partner_ids").await?;
            let ids = Value::from_vec(old_partner_ids.ids().iter().map(Id::to_value));
            new_event
                .call("write", &[vals! {"partner_ids": v!([v!([6, 0, ids])])}.into()], &Object::new())
                .await?;
        }
        Ok(Ret::Records(new_events))
    }
}

method! {
    /// `action_confirm(self)` (calendar_event.py:1243): the value of show_as
    /// for draft events is 'free' as the events are not yet confirmed and
    /// partners or resouces can still be allocated to other events. Once the
    /// draft state is removed from the events, they are shown as busy as the
    /// attendees receive a confirmation.
    pub async fn action_confirm(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.set("is_draft", false).await?;
        recs.set("show_as", "busy").await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_open_archive_or_unlink_wizard(self, requested_action,
    /// next_action=None)` (calendar_event.py:1250): this method allows users
    /// to manage some actions related to the archiving or deletion from the
    /// frontend. If the event belongs to a recurrence, then it shows a form
    /// offering to select which event of this one must be archived or deleted.
    /// If needed, it displays a wizard to approve the sending of the
    /// cancellation emails to the attendees. This wizard also allows to edit
    /// the cancellation email if only one event has been selected.
    ///
    /// :param requested_action: The action requested from the interface
    ///         triggering the method and can be "archive" or "unlink"
    /// :param next_action: The action to perform once the events are unlinked
    ///         or archived
    /// :return: Action to archive or unlink the event(s)
    pub async fn action_open_archive_or_unlink_wizard(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let requested_action: String = p.get("requested_action", String::new())?;
        let next_action_value: Value = p.opt("next_action")?.unwrap_or(Value::Bool(false));
        p.done()?;
        let next_action = if next_action_value.is_truthy() {
            next_action_value
        } else {
            v!({"type": "ir.actions.client", "tag": "soft_reload"})
        };
        if recs.ids().is_empty() {
            return Ok(Ret::Value(next_action));
        }

        let mut action = vals! {
            "type": "ir.actions.act_window",
            "views": v!([v!([false, "form"])]),
            "target": "new",
        };
        if recs.len() > 1 {
            let user_id = recs.recs("user_id").await?;
            let block_mail = ret_value(
                user_id.call("_has_any_active_synchronization", &[], &Object::new()).await?,
                "res.users._has_any_active_synchronization",
            )?;
            let ids = Value::from_vec(recs.ids().iter().map(Id::to_value));
            action.insert("name".into(), if requested_action == "archive" { v!("Archive events") } else { v!("Delete events") });
            action.insert("res_model".into(), v!("calendar.event.multi.archive.or.unlink.wizard"));
            action.insert("context".into(), v!({
                "default_calendar_event_ids": ids,
                "default_requested_action": requested_action.as_str(),
                // To avoid notify users when sync is activated as the external calendar will do it.
                "default_block_mail": block_mail,
                "dialog_size": "small",
                "next_action": next_action,
            }));
        } else {
            let id = recs.id()?;
            let partner_ids = recs.recs("partner_ids").await?;
            let user_id = recs.recs("user_id").await?;
            // Python: `self.env.user.partner_id == self.partner_ids`
            let env_partner = recs.env().user().recs("partner_id").await?;
            let same_partners = partner_ids == env_partner;
            let block_mail = same_partners
                || ret_value(
                    user_id.call("_has_any_active_synchronization", &[], &Object::new()).await?,
                    "res.users._has_any_active_synchronization",
                )?
                .is_truthy();
            action.insert("name".into(), if requested_action == "archive" { v!("Archive event") } else { v!("Delete event") });
            action.insert("res_model".into(), v!("calendar.event.archive.or.unlink.wizard"));
            action.insert("context".into(), v!({
                "default_calendar_event_id": id.to_value(),
                "default_requested_action": requested_action.as_str(),
                // To avoid notify users when sync is activated as the external calendar will do it.
                "default_block_mail": block_mail,
                "form_view_ref": "calendar.calendar_event_archive_or_unlink_wizard_view_form",
                "next_action": next_action,
            }));
        }
        Ok(Ret::Value(Value::Object(action)))
    }
}

method! {
    /// `_mail_get_operation_for_mail_message_operation(self,
    /// message_operation)` (calendar_event.py:1300): reading messages on
    /// private events requires write access, not just read access.
    pub async fn _mail_get_operation_for_mail_message_operation(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_operation: String = p.get("message_operation", String::new())?;
        p.done()?;
        let operations = cx.call_super(recs, args, kwargs).await?;
        if message_operation != "read" {
            return Ok(operations);
        }
        let partner_id = recs.env().user().recs("partner_id").await?.id()?;
        // Python: `Domain('privacy', '=', 'private')
        //          & (~Domain('attendee_ids.partner_id', '=', self.env.user.partner_id.id)).optimize(self)`
        let domain_private = Domain::condition("privacy", "=", CondValue::Value(v!("private")))
            .and_(
                Domain::condition("attendee_ids.partner_id", "=", CondValue::Value(partner_id.to_value()))
                    .not()
                    .optimize(recs)
                    .await?,
            );
        let entry = v!([domain_value(&domain_private), "write"]);
        let mut result = vec![entry];
        match operations {
            Ret::Value(value) => {
                if let Some(items) = value.as_slice() {
                    result.extend(items.iter().cloned());
                }
            }
            Ret::None => {}
            Ret::Records(_) => {
                return Err(OdooError::internal(
                    "_mail_get_operation_for_mail_message_operation super() did not return a value",
                ))
            }
        }
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

method! {
    /// `_attendees_values(self, partner_commands)` (calendar_event.py:1311).
    ///
    /// :param partner_commands: ORM commands for partner_id field (0 and 1
    ///         commands not supported)
    /// :return: associated attendee_ids ORM commands
    pub async fn _attendees_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_commands: Value = p.get("partner_commands", Value::Bool(false))?;
        p.done()?;
        // Python: `self.partner_ids.ids`
        let current_partner_ids: Vec<i64> =
            recs.recs("partner_ids").await?.ids().iter().filter_map(Id::as_i64).collect();
        let (removed_partner_ids, added_partner_ids) =
            attendee_partner_moves(&current_partner_ids, &partner_commands)?;

        let mut attendee_commands: Vec<Value> = Vec::new();
        // Python: `attendees_to_unlink = self.env['calendar.attendee'].search([...])`
        // on a non-empty self (an empty self has no attendee to remove)
        let attendees_to_unlink = if recs.is_empty() {
            recs.env().model("calendar.attendee").browse(())
        } else {
            ret_records(
                recs.env()
                    .model("calendar.attendee")
                    .call(
                        "search",
                        &[v!([
                            v!(["event_id", "in", rec_ids_value(recs)?]),
                            v!(["partner_id", "in", Value::from_vec(removed_partner_ids.iter().map(|id| Value::Int(*id)))]),
                        ])],
                        &Object::new(),
                    )
                    .await?,
                recs,
                "calendar.attendee.search",
            )?
        };
        for attendee in attendees_to_unlink.iter() {
            attendee_commands.push(v!([2, attendee.id()?.to_value()])); // Removes and delete
        }
        for partner_id in added_partner_ids {
            attendee_commands.push(v!([0, 0, vals! {"partner_id": partner_id}]));
        }
        Ok(Ret::Value(Value::from_vec(attendee_commands)))
    }
}

/// The command translation core of `_attendees_values`: the removed and added
/// partner ids of ``partner_commands`` against the event's current partner
/// ids. Insertion-ordered stand-ins for Python's list `+=` and sets (whose
/// iteration order is arbitrary; the port keeps the insertion order).
fn attendee_partner_moves(current_partner_ids: &[i64], partner_commands: &Value) -> OdooResult<(Vec<i64>, Vec<i64>)> {
    let mut removed_partner_ids: Vec<i64> = Vec::new();
    let mut added_partner_ids: Vec<i64> = Vec::new();

    // if commands are just integers, assume they are ids with the intent to `Command.set`
    let first_is_int = partner_commands
        .as_slice()
        .and_then(|items| items.first())
        .map(Value::is_number)
        .unwrap_or(false);
    let partner_commands = if first_is_int {
        v!([v!([6, 0, partner_commands.clone()])])
    } else {
        partner_commands.clone()
    };

    for command in partner_commands.as_slice().unwrap_or(&[]) {
        let Some(items) = command.as_slice() else { continue };
        match items.first().and_then(Value::as_i64) {
            // Remove partner (commands 2 and 3: delete / unlink)
            Some(2) | Some(3) => {
                if let Some(id) = items.get(1).and_then(Value::as_i64) {
                    removed_partner_ids.push(id);
                }
            }
            // Replace all
            Some(6) => {
                let new_ids = items.get(2).map(ids_of_value).unwrap_or_default();
                // Don't recreate attendee if partner already attend the event
                for id in current_partner_ids {
                    if !new_ids.contains(id) && !removed_partner_ids.contains(id) {
                        removed_partner_ids.push(*id);
                    }
                }
                for id in new_ids {
                    if !current_partner_ids.contains(&id) && !added_partner_ids.contains(&id) {
                        added_partner_ids.push(id);
                    }
                }
            }
            // Python: `op in (4, Command.link)`
            Some(4) => {
                if let Some(id) = items.get(1).and_then(Value::as_i64) {
                    if !current_partner_ids.contains(&id) && !added_partner_ids.contains(&id) {
                        added_partner_ids.push(id);
                    }
                }
            }
            _ => {} // commands 0 and 1 not supported
        }
    }
    Ok((removed_partner_ids, added_partner_ids))
}

method! {
    /// `_filtered_persistent(self)` (calendar_event.py:1351): meetings of self
    /// that made it to the database. A form being filled in writes on a draft
    /// record (see `_onchange_date`), which has no Discuss channel to create
    /// or keep in line yet: that happens once the meeting is really created,
    /// from values the user saved.
    pub async fn _filtered_persistent(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Records(recs.filtered_field("id").await?))
    }
}

/// Python: `self._get_recurrent_fields()` — the set of recurrence field names
/// (calendar_event.py:2148, unit calendar-mdl-calendar_event_3), crossing the
/// dynamic call as an array of strings.
async fn recurrent_fields(recs: &Records) -> OdooResult<Vec<String>> {
    let value = ret_value(recs.call("_get_recurrent_fields", &[], &Object::new()).await?, "_get_recurrent_fields")?;
    Ok(value
        .as_slice()
        .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default())
}
